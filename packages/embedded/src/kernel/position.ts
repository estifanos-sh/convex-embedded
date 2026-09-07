/**
 * Stable positions: the opaque token that names a place in an ordered container without naming an
 * index.
 *
 * An index is not a position. Two replicas editing concurrently disagree about every index in the
 * document within one round trip, so a token that carried one would name a different place on each
 * of them. What a token carries instead is a causal anchor — an element, a scalar, or an absolute
 * edge — plus the side of it the caller meant, and the index is derived at read time from whatever
 * the container currently holds.
 *
 * The affinity is the part that has no default (`law:crdt-binding-positions`). A caller who wants
 * text they type to extend a word says `left`; one who wants it to stay ahead of what follows says
 * `right`. Both are anchored on the same character, and no rule about which is more common could
 * pick correctly for the other case, so the token requires the answer rather than inventing one.
 */

import { concat, hex } from "./identity.js";

const encoder = new TextEncoder();

const DOMAIN = encoder.encode("convex-crdt/position/v1\0");

/** The whole token, whatever it anchors, sits under this. */
export const POSITION_MAX_BYTES = 160;

/** `law:crdt-identity-v1` — a text scalar's offset is a `u16` whose v1 ceiling is 32,767. */
export const MAX_SCALAR_OFFSET = 32_767;

const OPERATION_ID_BYTES = 25;
const SCALAR_ID_BYTES = OPERATION_ID_BYTES + 2;
const LINEAGE_BYTES = 32;

export type PositionKind = "sequence" | "text" | "tree";
export type Affinity = "left" | "right";

const KIND_TAGS: Readonly<Record<PositionKind, number>> = {
  sequence: 0x04,
  text: 0x05,
  tree: 0x06,
};
const AFFINITY_TAGS: Readonly<Record<Affinity, number>> = { left: 0x00, right: 0x01 };

export type Anchor =
  | { readonly at: "start" }
  | { readonly at: "end" }
  /** A sequence or tree placement the token was captured against. */
  | { readonly at: "position"; readonly positionId: Uint8Array }
  /** A text scalar, addressed as its authoring operation plus an offset into that operation's run. */
  | { readonly at: "scalar"; readonly operationId: Uint8Array; readonly offset: number };

export type Position = {
  readonly lineageKey: Uint8Array;
  readonly epoch: bigint;
  /** `null` is the schema-typed root; a dynamic container is named by the operation that created it. */
  readonly container: Uint8Array | null;
  readonly kind: PositionKind;
  /** Required for `tree` and forbidden otherwise; `null` is the tree's own root parent. */
  readonly treeParent?: Uint8Array | null;
  readonly affinity: Affinity;
  readonly anchor: Anchor;
};

export type PositionRejection =
  | "empty"
  | "unsupportedVersion"
  | "unknownContainer"
  | "unknownKind"
  | "unknownParent"
  | "unknownAffinity"
  | "unknownAnchor"
  | "trailingBytes"
  | "oversized"
  | "wrongKind"
  | "wrongSurface"
  | "crossContainer"
  | "crossLineage"
  | "crossEpoch"
  | "unknownAnchorIdentity"
  | "collectedAnchor"
  | "scalarOutOfRange"
  | "wrongTreeParent"
  | "zeroActor"
  | "invalidCaptureIndex"
  | "invalidCaptureAffinity";

export class PositionError extends Error {
  constructor(
    readonly rejection: PositionRejection,
    detail?: string,
  ) {
    super(detail === undefined ? rejection : `${rejection}: ${detail}`);
    this.name = "PositionError";
  }
}

function refuse(rejection: PositionRejection, detail?: string): never {
  throw new PositionError(rejection, detail);
}

const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

const u16be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value, false);
  return bytes;
};

const u8 = (value: number): Uint8Array => Uint8Array.of(value);

/**
 * A zero actor is not a valid identity anywhere in v1, so an identity carrying one is rejected
 * structurally rather than looked up and reported absent — the two are different failures and an
 * application told "unknown" would go looking for a row that could never have existed.
 */
const requireIdentity = (bytes: Uint8Array, width: number): Uint8Array => {
  if (bytes.length !== width) refuse("unknownAnchorIdentity", `${bytes.length} bytes`);
  if (bytes.subarray(0, 16).every((byte) => byte === 0)) refuse("zeroActor");
  return bytes;
};

/**
 * Which anchors each kind admits, and which absolute edge each affinity admits.
 *
 * The second is what keeps absolute start and end from becoming two spellings of one place: a left
 * token may take absolute start, a right token absolute end, and the opposite pair is refused. If
 * both were admitted, the same gap would have two canonical tokens and a cursor bound to one would
 * refuse the other for no reason a caller could see.
 */
const ANCHOR_TAGS: Readonly<Record<PositionKind, readonly number[]>> = {
  sequence: [0x00, 0x01, 0x02],
  text: [0x00, 0x01, 0x03],
  tree: [0x00, 0x01, 0x02],
};

export const encodePosition = (position: Position): Uint8Array => {
  const parts: Uint8Array[] = [DOMAIN, position.lineageKey, u64be(position.epoch)];
  parts.push(
    position.container === null
      ? u8(0x00)
      : concat(u8(0x01), requireIdentity(position.container, OPERATION_ID_BYTES)),
  );
  parts.push(u8(KIND_TAGS[position.kind]));
  if (position.kind === "tree") {
    const parent = position.treeParent ?? null;
    parts.push(
      parent === null ? u8(0x00) : concat(u8(0x01), requireIdentity(parent, OPERATION_ID_BYTES)),
    );
  } else if (position.treeParent !== undefined && position.treeParent !== null) {
    refuse("unknownParent", `a ${position.kind} token carries no tree parent`);
  }
  parts.push(u8(AFFINITY_TAGS[position.affinity]));
  switch (position.anchor.at) {
    case "start": {
      if (position.affinity !== "left") refuse("unknownAnchor", "absolute start is left-only");
      parts.push(u8(0x00));
      break;
    }
    case "end": {
      if (position.affinity !== "right") refuse("unknownAnchor", "absolute end is right-only");
      parts.push(u8(0x01));
      break;
    }
    case "position": {
      if (position.kind === "text") refuse("wrongKind", "text anchors a scalar, not a placement");
      parts.push(u8(0x02), requireIdentity(position.anchor.positionId, OPERATION_ID_BYTES));
      break;
    }
    case "scalar": {
      if (position.kind !== "text") refuse("wrongKind", `${position.kind} anchors a placement`);
      if (!Number.isSafeInteger(position.anchor.offset) || position.anchor.offset < 0) {
        refuse("scalarOutOfRange", `${position.anchor.offset}`);
      }
      if (position.anchor.offset > MAX_SCALAR_OFFSET) {
        refuse("scalarOutOfRange", `${position.anchor.offset} exceeds ${MAX_SCALAR_OFFSET}`);
      }
      parts.push(
        u8(0x03),
        requireIdentity(position.anchor.operationId, OPERATION_ID_BYTES),
        u16be(position.anchor.offset),
      );
      break;
    }
  }
  const bytes = concat(...parts);
  if (bytes.length > POSITION_MAX_BYTES) refuse("oversized", `${bytes.length} bytes`);
  return bytes;
};

class Reader {
  private at = 0;
  constructor(private readonly bytes: Uint8Array) {}

  take(count: number, rejection: PositionRejection): Uint8Array {
    if (this.at + count > this.bytes.length) refuse(rejection, "ran short");
    const slice = this.bytes.subarray(this.at, this.at + count);
    this.at += count;
    return slice;
  }

  byte(rejection: PositionRejection): number {
    return this.take(1, rejection)[0]!;
  }

  get done(): boolean {
    return this.at === this.bytes.length;
  }
}

/**
 * Decode a token, refusing anything the grammar does not spell.
 *
 * The order is structural first, then scope. A token that is not a token cannot be reported as
 * belonging to the wrong field: the scope check would be reading whatever bytes happened to sit at
 * the lineage offset, and its answer would be about nothing.
 */
export const decodePosition = (bytes: Uint8Array): Position => {
  if (bytes.length === 0) refuse("empty");
  if (bytes.length > POSITION_MAX_BYTES) refuse("oversized", `${bytes.length} bytes`);
  const reader = new Reader(bytes);
  const domain = reader.take(DOMAIN.length, "unsupportedVersion");
  if (hex(domain) !== hex(DOMAIN)) refuse("unsupportedVersion");
  const lineageKey = reader.take(LINEAGE_BYTES, "unsupportedVersion").slice();
  const epoch = new DataView(reader.take(8, "unsupportedVersion").slice().buffer).getBigUint64(
    0,
    false,
  );

  const containerTag = reader.byte("unknownContainer");
  let container: Uint8Array | null;
  if (containerTag === 0x00) container = null;
  else if (containerTag === 0x01) {
    container = requireIdentity(reader.take(OPERATION_ID_BYTES, "unknownContainer").slice(), 25);
  } else refuse("unknownContainer", `tag ${containerTag}`);

  const kindTag = reader.byte("unknownKind");
  const kind = (Object.keys(KIND_TAGS) as PositionKind[]).find((k) => KIND_TAGS[k] === kindTag);
  if (kind === undefined) refuse("unknownKind", `tag ${kindTag}`);

  let treeParent: Uint8Array | null | undefined;
  if (kind === "tree") {
    const parentTag = reader.byte("unknownParent");
    if (parentTag === 0x00) treeParent = null;
    else if (parentTag === 0x01) {
      treeParent = requireIdentity(reader.take(OPERATION_ID_BYTES, "unknownParent").slice(), 25);
    } else refuse("unknownParent", `tag ${parentTag}`);
  }

  const affinityTag = reader.byte("unknownAffinity");
  const affinity = (Object.keys(AFFINITY_TAGS) as Affinity[]).find(
    (a) => AFFINITY_TAGS[a] === affinityTag,
  );
  if (affinity === undefined) refuse("unknownAffinity", `tag ${affinityTag}`);

  const anchorTag = reader.byte("unknownAnchor");
  if (!ANCHOR_TAGS[kind].includes(anchorTag)) {
    refuse("unknownAnchor", `${kind} does not admit anchor tag ${anchorTag}`);
  }
  let anchor: Anchor;
  if (anchorTag === 0x00) {
    if (affinity !== "left") refuse("unknownAnchor", "absolute start is left-only");
    anchor = { at: "start" };
  } else if (anchorTag === 0x01) {
    if (affinity !== "right") refuse("unknownAnchor", "absolute end is right-only");
    anchor = { at: "end" };
  } else if (anchorTag === 0x02) {
    anchor = {
      at: "position",
      positionId: requireIdentity(reader.take(OPERATION_ID_BYTES, "unknownAnchor").slice(), 25),
    };
  } else {
    const scalar = reader.take(SCALAR_ID_BYTES, "unknownAnchor").slice();
    const operationId = requireIdentity(scalar.subarray(0, OPERATION_ID_BYTES), 25);
    const offset = new DataView(scalar.buffer).getUint16(OPERATION_ID_BYTES, false);
    if (offset > MAX_SCALAR_OFFSET) refuse("scalarOutOfRange", `${offset}`);
    anchor = { at: "scalar", operationId, offset };
  }

  if (!reader.done) refuse("trailingBytes");
  return {
    lineageKey,
    epoch,
    container,
    kind,
    ...(kind === "tree" ? { treeParent } : {}),
    affinity,
    anchor,
  };
};

export type PositionScope = {
  readonly lineageKey: Uint8Array;
  readonly epoch: bigint;
  readonly container: Uint8Array | null;
  readonly kind: PositionKind;
  /** A tree list names one parent; the token's historical parent must equal it exactly. */
  readonly treeParent?: Uint8Array | null;
};

const sameIdentity = (left: Uint8Array | null, right: Uint8Array | null | undefined): boolean =>
  left === null || left === undefined
    ? right === null || right === undefined
    : right !== null && right !== undefined && hex(left) === hex(right);

/**
 * Check a decoded token against the read it is being used on.
 *
 * Field before epoch, and epoch before container: a token from another field is a scope mismatch
 * whatever generation it names, and reporting the narrower failure first would send an application
 * looking for a restore that never happened.
 */
export const requirePositionScope = (position: Position, scope: PositionScope): Position => {
  if (hex(position.lineageKey) !== hex(scope.lineageKey)) refuse("crossLineage");
  if (position.epoch !== scope.epoch) refuse("crossEpoch");
  if (!sameIdentity(position.container, scope.container)) refuse("crossContainer");
  if (position.kind !== scope.kind) refuse("wrongSurface", `${position.kind} on ${scope.kind}`);
  if (position.kind === "tree" && !sameIdentity(scope.treeParent ?? null, position.treeParent)) {
    refuse("wrongTreeParent");
  }
  return position;
};

/**
 * Where a historical anchor resolves in the current visible sequence.
 *
 * `left` means the caller anchored to the item on its left, so the position sits immediately after
 * that anchor; `right` sits immediately before it. An anchor that is no longer visible — hidden,
 * retracted, losing a placement race, moved away, or suppressed as a cycle — stays locatable and
 * contributes no visible item, so both affinities collapse onto the same gap rather than the token
 * becoming unresolvable. That is the property that makes a token survive concurrent editing: the
 * character you anchored to being deleted moves your cursor, it does not invalidate it.
 */
export const locate = (
  anchor: {
    readonly visibleBefore: bigint;
    readonly emits: boolean;
  },
  affinity: Affinity,
): bigint =>
  affinity === "left" && anchor.emits ? anchor.visibleBefore + 1n : anchor.visibleBefore;

/**
 * Turn a materialized insertion index into an anchor side.
 *
 * The index is exact through the whole `u64` order-measure range, so it is a `bigint` rather than a
 * `number`: a document past 2^53 visible items would otherwise start returning indexes that are
 * close to right, which is worse than refusing.
 */
export const requireCaptureIndex = (index: bigint, visibleLength: bigint): bigint => {
  if (index < 0n || index > visibleLength) {
    refuse("invalidCaptureIndex", `${index} outside 0..${visibleLength}`);
  }
  return index;
};

export const requireCaptureAffinity = (affinity: unknown): Affinity => {
  if (affinity !== "left" && affinity !== "right") {
    refuse("invalidCaptureAffinity", `${String(affinity)} is neither "left" nor "right"`);
  }
  return affinity;
};
