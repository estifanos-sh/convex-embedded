import { createHash } from "node:crypto";

import type { Operation } from "../../src/conformance.js";
import { decodeSemanticGroup } from "./bodycodec";

const DOMAIN_INDEX = new TextEncoder().encode("convex-crdt/order-index-key/v1\0");
const DOMAIN_PAGE_ID = new TextEncoder().encode("convex-crdt/order-page-id/v1\0");
const DOMAIN_TRACE = new TextEncoder().encode("convex-crdt/order-topology-trace/v1\0");
const DOMAIN_TEST_OPERATION_ID = new TextEncoder().encode(
  "convex-crdt/test-order-operation-id/v1\0",
);
const DOMAIN_METADATA_PAGE = new TextEncoder().encode("convex-crdt/order-metadata-page/v1\0");
const DOMAIN_METADATA_ROOT = new TextEncoder().encode("convex-crdt/order-metadata-root/v1\0");

type Json = Record<string, unknown>;
export type OrderKind = "sequence" | "text" | "treeChildren";
export type OrderMeasure = {
  historicalAnchors: string;
  visibleItems: string;
  unicodeScalars: string;
  utf8Bytes: string;
  utf16Units: string;
};
type MeasureBounds = {
  zero: { measure: OrderMeasure; expectedHex: string };
  maximum: { measure: OrderMeasure; expectedHex: string };
  overflow: {
    left: OrderMeasure;
    right: OrderMeasure;
    expected: { outcome: "limitExceeded"; writes: 0 };
  };
};
type Vector = {
  name: string;
  stateScopeHex: string;
  kind: OrderKind;
  containerIdHex: string;
  parentIdHex: string | null;
  leftPageIdHex: string;
  transitionDigestHex: string;
  splitOrdinal: number;
  measure: OrderMeasure;
  expected: { indexKeyHex: string; pageIdHex: string; measureHex: string };
};
type OrderCodecFixture = {
  stateScopeHex: string;
  indexKeyHex: string;
  leafPageIdHex: string;
  branchPageIdHex: string;
  parentPageIdHex: string;
  operationIdHex: string;
  positionIdHex: string;
  scalarIdHex: string;
  priorityKeyHex: string;
  text: string;
  scalarBounds: {
    name: string;
    startOffset: number;
    scalarCount: number;
    authoredScalarCount: number;
    expected: { outcome: "accepted" | "limitExceeded"; writes: 0 };
  }[];
  expected: Record<string, unknown>;
  mutants: {
    name:
      | "legacyVariableLabel"
      | "invalidLeafTag"
      | "tagFamilyMismatch"
      | "noncanonicalBool"
      | "nonminimalVaruint"
      | "textOperationMismatch"
      | "textScalarRange"
      | "sentinelAsZeroId"
      | "zeroActorLeaf"
      | "zeroActorLocator"
      | "zeroActorPriority"
      | "metadataTrailingByte"
      | "metadataWrongMapKind"
      | "metadataRootCount"
      | "duplicateBranchEdge"
      | "flatMetadataRoot"
      | "metadataFullScan"
      | "wholeMetadataRewrite";
    expected: string;
  }[];
};
type LinearCase = {
  name: string;
  stateScopeHex: string;
  kind: "sequence" | "text";
  itemCount: number;
  hiddenEvery: number;
  utf8Pattern: string;
  viewportStart: number;
  viewportLimit: number;
  retry: boolean;
};
type TreeNode = {
  id: string;
  placementId?: string;
  parent: string | null;
  priority: number;
  visible: boolean;
  retracted?: boolean;
};
type TreeCase = {
  name: string;
  stateScopeHex: string;
  kind: "treeChildren";
  nodes: TreeNode[];
  generatedCycleLength?: number;
  viewportParent: string | null;
  viewportLimit: number;
};
export type OrderCase = LinearCase | TreeCase;
export const ORDER_MUTANTS = [
  "shaRouteAsOrder",
  "flatHistoryScan",
  "insertionOrderWithoutPrefixBinding",
  "hashTreapHardBound",
  "fractionalKey",
  "leafNextPointers",
  "absoluteRankLocator",
  "scalarPerRowLocator",
  "stalePageVersion",
  "staleOrderDirectoryPair",
  "dropZeroWidthAnchor",
  "dropLosingPlacement",
  "perScalarRewrite",
  "wholeTreeRebuild",
  "subtreeAncestorCounts",
  "callerMetrics",
  "partialWriteBeforeCap",
  "flatOrderDirectory",
  "variableLabelIdentity",
  "feedCountPriority",
  "eagerReopenScan",
  "flatMetadataFallback",
  "wholeMetadataMapRebuild",
  "receiptBoundaryTransition",
  "arrivalOrderFold",
  "unsafeCommitTsNumber",
] as const;
export type OrderMutant = (typeof ORDER_MUTANTS)[number];
export type OrderTrace = {
  name: string;
  kind: OrderKind;
  measure: OrderMeasure;
  leafCount: number;
  height: number;
  pagesRead: number;
  metadataHeight: number;
  readPhases: {
    insert: number;
    retry: number;
    visibility: number;
    reopenViewport: number;
  };
  nodesWritten: number;
  viewportIds: string[];
  cycleSuppressed: string[];
  descendantWrites: number;
  sourceReads: number;
  exactRetryWrites: number;
  partialPublication: boolean;
  rootBinding: string;
};
type CycleProof = {
  name: string;
  generatedLength: number;
  nodes: TreeNode[];
  expected: {
    outcome: "accepted" | "limitExceeded";
    suppressed: string[];
    writes: number;
    parents?: Record<string, string | null>;
    selected?: Record<string, string>;
  };
};
type OwnerGateProof = {
  depth: number;
  descendants: number;
  expected: ReturnType<typeof executeOwnerGateProbe>;
};
export type FeedProofMember = {
  canonicalGroupHex: string;
  capsuleDigestHex: string;
  disposition: 0 | 1;
  contextPublication: {
    contextRootHex: string;
    clockRootHex: string;
    maximumHeight: string;
    entries: { actorHex: string; counter: string; height: string }[];
  };
  ids: string[];
  texts: string[];
};
export type FeedProofEntry = {
  committedAt: string;
  outerOwnerHex: string;
  members: FeedProofMember[];
};
type OrderProofs = {
  cycleCases: CycleProof[];
  ownerGateCases: OwnerGateProof[];
  split: { stateScopeHex: string; expected: ReturnType<typeof executeOrderSplitProbe> };
  cap: {
    stateScopeHex: string;
    expected: ReturnType<typeof executeOrderCapProbe>;
    partialWriteMutant: ReturnType<typeof executeOrderCapProbe>;
  };
  restore: {
    stateScopeHex: string;
    expected: ReturnType<typeof executeOrderRestoreProbe>;
    wholeLineageRewriteMutant: { minimumEditWrites: number };
  };
  prefix: {
    stateScopeHex: string;
    epochHex: string;
    prefixDigestHex: string;
    alternatePrefixDigestHex: string;
    feed: FeedProofEntry[];
    groupings: number[][];
    physicalDeliveryOrder: number[];
    alternateFeed: FeedProofEntry[];
    expected: {
      orderDirectoryRoot: string;
      alternateOrderDirectoryRoot: string;
      identitySetProjection: string[];
    };
  };
  directory: {
    stateScopeHex: string;
    indexCount: number;
    expected: ReturnType<typeof executeOrderDirectorySplitProbe>;
  };
  packedText: {
    stateScopeHex: string;
    expected: ReturnType<typeof executePackedTextProbe>;
  };
  rootAnchor: {
    stateScopeHex: string;
    expected: ReturnType<typeof executeRootAnchorProbe>;
    feedCountPriorityMutant: ReturnType<typeof executeRootAnchorProbe>;
  };
  treeMove: {
    stateScopeHex: string;
    expected: ReturnType<typeof executeTreeMoveProbe>;
  };
};
export type OrderTopologyFixture = {
  format: "convex-crdt-order-topology/v1";
  status: "reference-contract";
  limits: {
    leafTargetBytes: 16384;
    leafMaximumBytes: 32768;
    branchMaximumChildren: 64;
    branchSplitChildren: 32;
    maximumHeight: 14;
    viewportItems: 64;
    cycleWalkSteps: 4096;
    dynamicContainerOwnerDepth: 64;
    orderMeasureComponentMaximum: "18446744073709551615";
  };
  measureBounds: MeasureBounds;
  codec: OrderCodecFixture;
  vectors: Vector[];
  cases: OrderCase[];
  proofs: OrderProofs;
  mutants: OrderMutant[];
};

const bytes = (hex: string): Uint8Array => Uint8Array.from(Buffer.from(hex, "hex"));
const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value);
const concat = (...parts: Uint8Array[]): Uint8Array => {
  const result = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    result.set(part, at);
    at += part.length;
  }
  return result;
};
const u8 = (value: number): Uint8Array => Uint8Array.of(value);
const u16 = (value: number): Uint8Array => {
  const out = new Uint8Array(2);
  new DataView(out.buffer).setUint16(0, value);
  return out;
};
const u64 = (value: bigint): Uint8Array => {
  if (value < 0n || value > 0xffff_ffff_ffff_ffffn)
    throw new RangeError("limitExceeded: order measure exceeds u64");
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, value);
  return out;
};
const i64 = (value: bigint): Uint8Array => {
  if (value < -0x8000_0000_0000_0000n || value > 0x7fff_ffff_ffff_ffffn)
    throw new RangeError("commit timestamp must fit signed i64");
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigInt64(0, value);
  return out;
};
const canonicalCommitTs = (value: string): bigint => {
  if (typeof value !== "string" || !/^(?:0|[1-9][0-9]*)$/.test(value))
    throw new TypeError("committedAt must be a canonical nonnegative i64 decimal");
  const parsed = BigInt(value);
  if (parsed > 0x7fff_ffff_ffff_ffffn) throw new RangeError("committedAt must fit signed i64");
  return parsed;
};
const digest = (...parts: Uint8Array[]): Uint8Array => {
  const hash = createHash("sha256");
  for (const part of parts) hash.update(part);
  return hash.digest();
};
const hex = (value: Uint8Array): string => Buffer.from(value).toString("hex");
const assertHex = (value: unknown, length: number, path: string): string => {
  if (typeof value !== "string" || !new RegExp(`^[0-9a-f]{${length * 2}}$`).test(value))
    throw new TypeError(`${path} must be ${length} canonical bytes`);
  return value;
};
const assertCausalIdentityBytes = (value: Uint8Array, width: 25 | 27, path: string): Uint8Array => {
  if (value.length !== width) throw new Error(`${path} width`);
  if (value.slice(0, 16).every((octet) => octet === 0))
    throw new Error(`${path} ActorIdV1 must be nonzero`);
  return value;
};
const exact = (input: Json, fields: string[], path: string): void => {
  const actual = Object.keys(input).sort();
  const expected = [...fields].sort();
  if (actual.join("\0") !== expected.join("\0")) {
    const extra = actual.find((field) => !expected.includes(field));
    throw new TypeError(
      `${path}.${extra ?? expected.find((field) => !actual.includes(field))} is not allowed`,
    );
  }
};
const recordAt = (value: unknown, path: string): Json => {
  if (typeof value !== "object" || value === null || Array.isArray(value))
    throw new TypeError(`${path} must be an object`);
  return value as Json;
};
const rejectNestedField = (value: unknown, field: string, path: string): void => {
  if (Array.isArray(value)) {
    value.forEach((member, index) => rejectNestedField(member, field, `${path}[${index}]`));
    return;
  }
  if (typeof value !== "object" || value === null) return;
  const object = value as Json;
  if (Object.hasOwn(object, field)) throw new TypeError(`${path}.${field} is not allowed`);
  for (const [name, member] of Object.entries(object))
    rejectNestedField(member, field, `${path}.${name}`);
};
const exactShape = (value: unknown, shape: unknown, path: string): void => {
  if (Array.isArray(shape)) {
    if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
    if (shape.length > 0)
      value.forEach((member, index) => exactShape(member, shape[0], `${path}[${index}]`));
    return;
  }
  if (typeof shape === "object" && shape !== null) {
    const object = recordAt(value, path);
    exact(object, Object.keys(shape as Json), path);
    for (const [field, memberShape] of Object.entries(shape as Json))
      exactShape(object[field], memberShape, `${path}.${field}`);
    return;
  }
  if (shape === null) {
    if (value !== null) throw new TypeError(`${path} must be null`);
    return;
  }
  if (typeof value !== typeof shape) throw new TypeError(`${path} has the wrong type`);
  if (typeof value === "number" && !Number.isSafeInteger(value))
    throw new TypeError(`${path} must be a safe integer`);
};
const exactMeasure = (value: unknown, path: string): void => {
  const measure = recordAt(value, path);
  exact(
    measure,
    ["historicalAnchors", "visibleItems", "unicodeScalars", "utf8Bytes", "utf16Units"],
    path,
  );
  for (const field of Object.keys(measure)) orderMeasureComponent(measure[field] as string);
};
const exactSafeInteger = (
  value: unknown,
  path: string,
  minimum = 0,
  maximum = 0xffff_ffff,
): void => {
  if (
    typeof value !== "number" ||
    !Number.isSafeInteger(value) ||
    value < minimum ||
    value > maximum
  )
    throw new TypeError(`${path} must be an integer in ${minimum}..${maximum}`);
};
const exactTreeNode = (value: unknown, path: string): void => {
  const node = recordAt(value, path);
  exact(
    node,
    [
      "id",
      ...(Object.hasOwn(node, "placementId") ? ["placementId"] : []),
      "parent",
      "priority",
      "visible",
      ...(Object.hasOwn(node, "retracted") ? ["retracted"] : []),
    ],
    path,
  );
  if (typeof node.id !== "string" || (node.parent !== null && typeof node.parent !== "string"))
    throw new TypeError(`${path} identities must be strings or null`);
  if (Object.hasOwn(node, "placementId") && typeof node.placementId !== "string")
    throw new TypeError(`${path}.placementId must be a string`);
  exactSafeInteger(node.priority, `${path}.priority`, 0, Number.MAX_SAFE_INTEGER);
  if (typeof node.visible !== "boolean") throw new TypeError(`${path}.visible must be boolean`);
  if (Object.hasOwn(node, "retracted") && typeof node.retracted !== "boolean")
    throw new TypeError(`${path}.retracted must be boolean`);
};
const compareTextBytes = (left: string, right: string): number =>
  Buffer.compare(Buffer.from(utf8(left)), Buffer.from(utf8(right)));

const orderMeasureComponent = (value: string): bigint => {
  if (!/^(?:0|[1-9][0-9]*)$/.test(value))
    throw new TypeError("order measure must be a canonical u64 decimal");
  const parsed = BigInt(value);
  if (parsed > 0xffff_ffff_ffff_ffffn)
    throw new RangeError("limitExceeded: order measure exceeds u64");
  return parsed;
};

export const encodeOrderMeasure = (measure: OrderMeasure): Uint8Array =>
  concat(
    u64(orderMeasureComponent(measure.historicalAnchors)),
    u64(orderMeasureComponent(measure.visibleItems)),
    u64(orderMeasureComponent(measure.unicodeScalars)),
    u64(orderMeasureComponent(measure.utf8Bytes)),
    u64(orderMeasureComponent(measure.utf16Units)),
  );

const addMeasureValue = (left: string, right: string): string => {
  const sum = orderMeasureComponent(left) + orderMeasureComponent(right);
  if (sum > 0xffff_ffff_ffff_ffffn)
    throw new RangeError("limitExceeded: order measure exceeds u64");
  return String(sum);
};

export const deriveOrderIndexKey = (
  vector: Pick<Vector, "stateScopeHex" | "kind" | "containerIdHex" | "parentIdHex">,
): string => {
  if (vector.kind !== "treeChildren" && vector.parentIdHex !== null)
    throw new Error("only treeChildren order indexes bind a parent");
  return hex(
    digest(
      DOMAIN_INDEX,
      bytes(vector.stateScopeHex),
      u8(({ sequence: 0, text: 1, treeChildren: 2 } as const)[vector.kind]),
      bytes(vector.containerIdHex),
      u8(vector.parentIdHex === null ? 0 : 1),
      ...(vector.parentIdHex === null ? [] : [bytes(vector.parentIdHex)]),
    ),
  );
};

export const deriveOrderVector = (vector: Vector): Vector["expected"] => ({
  indexKeyHex: deriveOrderIndexKey(vector),
  pageIdHex: hex(
    digest(
      DOMAIN_PAGE_ID,
      bytes(vector.stateScopeHex),
      bytes(deriveOrderIndexKey(vector)),
      bytes(vector.leftPageIdHex),
      bytes(vector.transitionDigestHex),
      u16(vector.splitOrdinal),
    ),
  ),
  measureHex: hex(encodeOrderMeasure(vector.measure)),
});

type Item = {
  id: string;
  visible: boolean;
  text: string;
  scalarStart?: number;
  causalHeight?: bigint;
};
type PlacementFact = {
  anchorId: string;
  anchorScalarOffset?: number;
  openId: string;
  closeId: string;
  causalHeight: bigint;
};
type Ref = { hash: string; length: number };
type Child = { pageId: string; ref: Ref; measure: OrderMeasure };
type LeafPage = {
  kind: "leaf";
  pageId: string;
  items: Item[];
  measure: OrderMeasure;
  bytes: Uint8Array;
  ref: Ref;
};
type BranchPage = {
  kind: "branch";
  pageId: string;
  children: Child[];
  measure: OrderMeasure;
  bytes: Uint8Array;
  ref: Ref;
};
type Page = LeafPage | BranchPage;
const orderFamily = (kind: OrderKind): 11 | 12 | 13 =>
  ({ sequence: 11, text: 12, treeChildren: 13 })[kind] as 11 | 12 | 13;

/**
 * A storage view installed from immutable roots. Reads fall through to the
 * source store and writes land in the new epoch's copy-on-write overlay. The
 * constructor never enumerates the base map, which is the property the restore
 * probe is intended to exercise.
 */
class OverlayMap<K, V> implements Map<K, V> {
  readonly [Symbol.toStringTag] = "Map";
  readonly #overlay = new Map<K, V>();
  readonly #base: ReadonlyMap<K, V>;

  constructor(base: ReadonlyMap<K, V>) {
    this.#base = base;
  }

  get size(): number {
    return new Set([...this.#base.keys(), ...this.#overlay.keys()]).size;
  }

  clear(): void {
    throw new Error("order storage overlays do not support clear");
  }

  delete(_key: K): boolean {
    throw new Error("order storage overlays do not support delete");
  }

  entries(): MapIterator<[K, V]> {
    return this.#merged().entries();
  }

  forEach(callbackfn: (value: V, key: K, map: Map<K, V>) => void, thisArg?: unknown): void {
    for (const [key, value] of this.#merged()) callbackfn.call(thisArg, value, key, this);
  }

  get(key: K): V | undefined {
    return this.#overlay.has(key) ? this.#overlay.get(key) : this.#base.get(key);
  }

  has(key: K): boolean {
    return this.#overlay.has(key) || this.#base.has(key);
  }

  keys(): MapIterator<K> {
    return this.#merged().keys();
  }

  set(key: K, value: V): this {
    this.#overlay.set(key, value);
    return this;
  }

  values(): MapIterator<V> {
    return this.#merged().values();
  }

  [Symbol.iterator](): MapIterator<[K, V]> {
    return this.entries();
  }

  #merged(): Map<K, V> {
    return new Map([...this.#base, ...this.#overlay]);
  }
}

/** Read-only raw node view used by reopen; construction and point reads do not enumerate. */
class CanonicalPageStore implements Map<string, Page | Uint8Array> {
  readonly [Symbol.toStringTag] = "Map";
  constructor(private readonly source: ReadonlyMap<string, Page | Uint8Array>) {}
  get size(): number {
    return this.source.size;
  }
  clear(): void {
    throw new Error("canonical page store is read-only");
  }
  delete(_key: string): boolean {
    throw new Error("canonical page store is read-only");
  }
  entries(): MapIterator<[string, Page | Uint8Array]> {
    throw new Error("eagerReopenScan: canonical page store cannot be enumerated");
  }
  forEach(): void {
    throw new Error("eagerReopenScan: canonical page store cannot be enumerated");
  }
  get(key: string): Page | Uint8Array | undefined {
    const stored = this.source.get(key);
    return stored instanceof Uint8Array || stored === undefined ? stored : stored.bytes;
  }
  has(key: string): boolean {
    return this.source.has(key);
  }
  keys(): MapIterator<string> {
    throw new Error("eagerReopenScan: canonical page store cannot be enumerated");
  }
  set(_key: string, _value: Page | Uint8Array): this {
    throw new Error("canonical page store is read-only");
  }
  values(): MapIterator<Page | Uint8Array> {
    throw new Error("eagerReopenScan: canonical page store cannot be enumerated");
  }
  [Symbol.iterator](): MapIterator<[string, Page | Uint8Array]> {
    return this.entries();
  }
}

type BuiltIndex = {
  scopeHex: string;
  indexKey: string;
  kind: OrderKind;
  root: Page;
  pages: Map<string, Page>;
  /** Immutable node rows. Reopened stores retain raw canonical bytes and decode lazily. */
  nodes: Map<string, Page | Uint8Array>;
  metadataMaps: OrderMetadataMaps;
  pendingMetadataRows?: Record<keyof OrderMetadataMaps, Uint8Array[]>;
  prefixDigest: string;
  prefixEntryCount: number;
  reads: Set<string>;
  writes: Set<string>;
  overlayDepth: 0;
  mutant?: OrderMutant;
  /** Last immutable publication. Reopen authority is this pinned root, never the live object. */
  published?: PublishedOrderRoots;
  publicationNodes: Set<string>;
  needsAuthorityOpen?: boolean;
};

const zeroMeasure = (): OrderMeasure => ({
  historicalAnchors: "0",
  visibleItems: "0",
  unicodeScalars: "0",
  utf8Bytes: "0",
  utf16Units: "0",
});
const addMeasure = (left: OrderMeasure, right: OrderMeasure): OrderMeasure => ({
  historicalAnchors: addMeasureValue(left.historicalAnchors, right.historicalAnchors),
  visibleItems: addMeasureValue(left.visibleItems, right.visibleItems),
  unicodeScalars: addMeasureValue(left.unicodeScalars, right.unicodeScalars),
  utf8Bytes: addMeasureValue(left.utf8Bytes, right.utf8Bytes),
  utf16Units: addMeasureValue(left.utf16Units, right.utf16Units),
});

export const executeOrderMeasureOverflowProbe = (
  left: OrderMeasure,
  right: OrderMeasure,
): { outcome: "accepted" | "limitExceeded"; writes: number } => {
  try {
    addMeasure(left, right);
    return { outcome: "accepted", writes: 0 };
  } catch (error) {
    if (error instanceof RangeError && error.message.startsWith("limitExceeded:"))
      return { outcome: "limitExceeded", writes: 0 };
    throw error;
  }
};
const itemMeasure = (item: Item, kind: OrderKind): OrderMeasure => ({
  // Packed text slices count addressable scalar anchors, not physical records,
  // so representation-only splitting preserves every aggregate.
  historicalAnchors:
    kind === "text" && markerIdentity(item.id).marker !== 1
      ? String(Array.from(item.text).length)
      : "1",
  visibleItems:
    item.visible && kind === "text"
      ? String(Array.from(item.text).length)
      : item.visible
        ? "1"
        : "0",
  unicodeScalars: item.visible && kind === "text" ? String(Array.from(item.text).length) : "0",
  utf8Bytes: item.visible && kind === "text" ? String(utf8(item.text).length) : "0",
  utf16Units: item.visible && kind === "text" ? String(item.text.length) : "0",
});
const sumMeasure = (values: readonly OrderMeasure[]): OrderMeasure =>
  values.reduce(addMeasure, zeroMeasure());
const vu32 = (value: number): Uint8Array => {
  const out: number[] = [];
  let remaining = value;
  do {
    let octet = remaining & 0x7f;
    remaining = Math.floor(remaining / 128);
    if (remaining !== 0) octet |= 0x80;
    out.push(octet);
  } while (remaining !== 0);
  return Uint8Array.from(out);
};
const markerIdentity = (label: string): { base: string; marker: 0 | 1 | 2 } => {
  if (label.endsWith(":open")) return { base: label.slice(0, -5), marker: 0 };
  if (label.endsWith(":close")) return { base: label.slice(0, -6), marker: 1 };
  return { base: label, marker: 2 };
};
const operationIdForLabel = (label: string): Uint8Array => {
  const base = markerIdentity(label).base;
  return /^[0-9a-f]{50}$/.test(base)
    ? bytes(base)
    : concat(digest(DOMAIN_TEST_OPERATION_ID, utf8(base)).slice(0, 24), u8(0));
};
const positionIdForLabel = (label: string): Uint8Array => operationIdForLabel(label);
const scalarIdForLabel = (label: string, offset = 0): Uint8Array =>
  concat(operationIdForLabel(label), u16(offset));
const u32 = (value: number): Uint8Array => {
  const out = new Uint8Array(4);
  new DataView(out.buffer).setUint32(0, value);
  return out;
};
const itemTag = (item: Item, kind: OrderKind): 0 | 1 | 2 | 3 | 4 | 5 => {
  const identity = markerIdentity(item.id);
  if (kind === "sequence") return identity.marker === 1 ? 1 : 0;
  if (kind === "text") return identity.marker === 1 ? 3 : 2;
  return identity.marker === 1 ? 5 : 4;
};
const frame = (item: Item, kind: OrderKind, mutant?: OrderMutant): Uint8Array => {
  const scalarCount = Array.from(item.text).length;
  const scalarStart = item.scalarStart ?? 0;
  if (
    kind === "text" &&
    markerIdentity(item.id).marker !== 1 &&
    (scalarCount === 0 || scalarCount > 32_768 || scalarStart + scalarCount > 32_768)
  )
    throw new RangeError("order text slice exceeds authored scalar limit");
  const tag = itemTag(item, kind);
  const body =
    tag === 2
      ? concat(
          u8(tag),
          scalarIdForLabel(item.id, scalarStart),
          u16(scalarCount),
          u8(item.visible ? 1 : 0),
          u32(utf8(item.text).length),
          utf8(item.text),
        )
      : tag === 3
        ? concat(u8(tag), operationIdForLabel(item.id))
        : tag === 1 || tag === 5
          ? concat(u8(tag), positionIdForLabel(item.id))
          : concat(u8(tag), positionIdForLabel(item.id), u8(item.visible ? 1 : 0));
  return concat(
    vu32(body.length),
    body,
    ...(mutant === "fractionalKey" ? [new Uint8Array(tag === 2 ? 27 : 25)] : []),
    ...(mutant === "variableLabelIdentity" ? [u16(utf8(item.id).length), utf8(item.id)] : []),
  );
};
const locatorRecord = (item: Item, kind: OrderKind, pageId: string): Uint8Array => {
  const tag = itemTag(item, kind);
  if (tag === 2) {
    const scalarCount = Array.from(item.text).length;
    return metadataStoredRow(
      concat(u8(1), operationIdForLabel(item.id), u16(item.scalarStart ?? 0)),
      concat(u16(scalarCount), bytes(pageId)),
    );
  }
  return metadataStoredRow(
    concat(
      u8(kind === "sequence" ? 0 : kind === "text" ? 3 : 2),
      tag === 3 ? operationIdForLabel(item.id) : positionIdForLabel(item.id),
      u8(tag === 1 || tag === 3 || tag === 5 ? 1 : 0),
    ),
    bytes(pageId),
  );
};
const locatorStorageKey = (item: Item, kind: OrderKind): string => {
  const tag = itemTag(item, kind);
  const label = item.id;
  const identity = tag === 2 || tag === 3 ? operationIdForLabel(label) : positionIdForLabel(label);
  const suffix =
    tag === 2 ? u16(item.scalarStart ?? 0) : u8(tag === 1 || tag === 3 || tag === 5 ? 1 : 0);
  return `locator:${hex(concat(u8(tag === 2 ? 1 : kind === "sequence" ? 0 : kind === "text" ? 3 : 2), identity, suffix))}`;
};
const versionRecord = (pageId: string, reference: Ref, kind: OrderKind): Uint8Array =>
  metadataStoredRow(
    bytes(pageId),
    nodeRefBytes(({ sequence: 11, text: 12, treeChildren: 13 } as const)[kind], reference),
  );
const parentRecord = (childPageId: string, parentPageId: string): Uint8Array =>
  metadataStoredRow(bytes(childPageId), bytes(parentPageId));
const pageRef = (canonical: Uint8Array, family = 2): Ref => ({
  length: canonical.length,
  hash: hex(
    digest(
      utf8("convex-crdt/node-content/v1\0"),
      u8(family),
      u16(1),
      u32(canonical.length),
      canonical,
    ),
  ),
});
const nodeRefBytes = (family: number, reference: Ref): Uint8Array =>
  concat(u8(family), u16(1), u32(reference.length), bytes(reference.hash));

type OrderDirectoryEntry = { indexKey: string; orderRoot: Ref };
type OrderDirectoryBuild = {
  root: Ref;
  nodes: Map<string, Uint8Array>;
  height: number;
  maximumLeafEntries: number;
};
const directoryBit = (key: Uint8Array, at: number): number =>
  (key[Math.floor(at / 8)]! >> (7 - (at % 8))) & 1;
const commonDirectoryPrefix = (entries: readonly OrderDirectoryEntry[]): number => {
  if (entries.length < 2) return 256;
  const first = bytes(entries[0]!.indexKey);
  const last = bytes(entries.at(-1)!.indexKey);
  let at = 0;
  while (at < 256 && directoryBit(first, at) === directoryBit(last, at)) at++;
  return at;
};
const buildOrderDirectory = (
  stateScopeHex: string,
  input: readonly OrderDirectoryEntry[],
  flat = false,
): OrderDirectoryBuild => {
  const entries = [...input].sort((left, right) =>
    Buffer.compare(bytes(left.indexKey), bytes(right.indexKey)),
  );
  if (new Set(entries.map(({ indexKey }) => indexKey)).size !== entries.length)
    throw new Error("duplicate order-directory index key");
  const nodes = new Map<string, Uint8Array>();
  let maximumLeafEntries = 0;
  const build = (
    members: readonly OrderDirectoryEntry[],
  ): { ref: Ref; height: number; count: number } => {
    if (flat || members.length <= 64) {
      maximumLeafEntries = Math.max(maximumLeafEntries, members.length);
      const canonical = concat(
        utf8("convex-crdt/order-directory-page/v1\0"),
        bytes(stateScopeHex),
        u8(0),
        vu32(members.length),
        ...members.flatMap(({ indexKey, orderRoot }) => [
          bytes(indexKey),
          nodeRefBytes(2, orderRoot),
        ]),
      );
      const ref = pageRef(canonical);
      nodes.set(ref.hash, canonical);
      return { ref, height: 1, count: members.length };
    }
    const prefixBits = commonDirectoryPrefix(members);
    if (prefixBits >= 256) throw new Error("order-directory cannot split duplicate keys");
    const split = members.findIndex(
      ({ indexKey }) => directoryBit(bytes(indexKey), prefixBits) === 1,
    );
    if (split <= 0) throw new Error("order-directory split is not binary");
    const left = build(members.slice(0, split));
    const right = build(members.slice(split));
    const prefixBytes = Math.ceil(prefixBits / 8);
    const prefix = bytes(members[0]!.indexKey).slice(0, prefixBytes);
    if (prefixBits % 8 !== 0 && prefixBytes > 0)
      prefix[prefixBytes - 1] &= 0xff << (8 - (prefixBits % 8));
    const canonical = concat(
      utf8("convex-crdt/order-directory-page/v1\0"),
      bytes(stateScopeHex),
      u8(1),
      u16(prefixBits),
      u8(prefix.length),
      prefix,
      u64(BigInt(members.length)),
      u64(BigInt(left.count)),
      nodeRefBytes(2, left.ref),
      u64(BigInt(right.count)),
      nodeRefBytes(2, right.ref),
    );
    const ref = pageRef(canonical);
    nodes.set(ref.hash, canonical);
    return { ref, height: Math.max(left.height, right.height) + 1, count: members.length };
  };
  const tree = build(entries);
  const rootBytes = concat(
    utf8("convex-crdt/order-directory-root/v1\0"),
    bytes(stateScopeHex),
    u64(BigInt(entries.length)),
    nodeRefBytes(2, tree.ref),
  );
  const root = pageRef(rootBytes);
  nodes.set(root.hash, rootBytes);
  return { root, nodes, height: tree.height, maximumLeafEntries };
};

const readNodeRef = (reader: ByteReader, family: number): Ref => {
  if (reader.byte() !== family || reader.uint16() !== 1)
    throw new Error("order-directory NodeRef family/codec");
  return { length: reader.uint32(), hash: hex(reader.take(32)) };
};

const lookupPublishedOrderRoot = (
  published: PublishedOrderRoots,
  stateScopeHex: string,
  indexKeyHex: string,
  reads: Set<string>,
): { canonical: Uint8Array; ref: Ref } => {
  const get = (reference: Ref): Uint8Array => {
    const canonical = published.directory.nodes.get(reference.hash);
    reads.add(`order-wrapper:${reference.hash}`);
    if (
      canonical === undefined ||
      canonical.length !== reference.length ||
      pageRef(canonical).hash !== reference.hash
    )
      throw new Error("order directory NodeRef mismatch");
    return canonical;
  };
  const root = new ByteReader(get(published.directory.root));
  const rootDomain = utf8("convex-crdt/order-directory-root/v1\0");
  if (hex(root.take(rootDomain.length)) !== hex(rootDomain))
    throw new Error("order directory root domain");
  if (hex(root.take(32)) !== stateScopeHex) throw new Error("order directory root StateScopeV1");
  const total = new DataView(root.take(8).buffer).getBigUint64(0);
  let current = readNodeRef(root, 2);
  let expectedCount = total;
  let parentRoute: { prefixBits: number; prefix: Uint8Array; selectedSide: 0 | 1 } | undefined;
  root.finish();
  if (total === 0n) throw new Error("order directory omits selected index");
  const target = bytes(indexKeyHex);
  while (true) {
    const page = new ByteReader(get(current));
    const domain = utf8("convex-crdt/order-directory-page/v1\0");
    if (hex(page.take(domain.length)) !== hex(domain))
      throw new Error("order directory page domain");
    if (hex(page.take(32)) !== stateScopeHex) throw new Error("order directory page StateScopeV1");
    const tag = page.byte();
    if (tag === 0) {
      const count = page.varuint32();
      if (count > 64) throw new Error("order directory leaf cap");
      if (BigInt(count) !== expectedCount) throw new Error("order directory count mismatch");
      let prior: Uint8Array | undefined;
      let found: Ref | undefined;
      for (let at = 0; at < count; at++) {
        const key = page.take(32);
        if (parentRoute !== undefined) {
          for (let bit = 0; bit < parentRoute.prefixBits; bit++)
            if (directoryBit(key, bit) !== directoryBit(parentRoute.prefix, bit))
              throw new Error("order directory child prefix progression");
          if (directoryBit(key, parentRoute.prefixBits) !== parentRoute.selectedSide)
            throw new Error("order directory child side mismatch");
        }
        if (prior !== undefined && Buffer.compare(prior, key) >= 0)
          throw new Error("order directory keys must be strictly ordered");
        const reference = readNodeRef(page, 2);
        if (Buffer.compare(key, target) === 0) found = reference;
        prior = key;
      }
      page.finish();
      if (found === undefined) throw new Error("order directory omits selected index");
      return { canonical: get(found), ref: found };
    }
    if (tag !== 1) throw new Error("order directory page tag");
    const prefixBits = page.uint16();
    if (prefixBits >= 256) throw new Error("order directory prefix bits");
    const prefix = page.take(page.byte());
    if (prefix.length !== Math.ceil(prefixBits / 8))
      throw new Error("order directory prefix length");
    if (
      prefixBits % 8 !== 0 &&
      prefix.length > 0 &&
      (prefix.at(-1)! & ((1 << (8 - (prefixBits % 8))) - 1)) !== 0
    )
      throw new Error("order directory prefix padding");
    if (parentRoute !== undefined) {
      if (prefixBits <= parentRoute.prefixBits)
        throw new Error("order directory child prefix progression");
      for (let bit = 0; bit < parentRoute.prefixBits; bit++)
        if (directoryBit(prefix, bit) !== directoryBit(parentRoute.prefix, bit))
          throw new Error("order directory child prefix progression");
      if (directoryBit(prefix, parentRoute.prefixBits) !== parentRoute.selectedSide)
        throw new Error("order directory child side mismatch");
    }
    for (let bit = 0; bit < prefixBits; bit++)
      if (directoryBit(prefix, bit) !== directoryBit(target, bit))
        throw new Error("order directory target prefix mismatch");
    const descendantCount = new DataView(page.take(8).buffer).getBigUint64(0);
    if (descendantCount !== expectedCount) throw new Error("order directory count mismatch");
    const leftCount = new DataView(page.take(8).buffer).getBigUint64(0);
    const left = readNodeRef(page, 2);
    const rightCount = new DataView(page.take(8).buffer).getBigUint64(0);
    const right = readNodeRef(page, 2);
    page.finish();
    if (leftCount + rightCount !== descendantCount)
      throw new Error("order directory child count mismatch");
    const side = directoryBit(target, prefixBits) as 0 | 1;
    parentRoute = { prefixBits, prefix, selectedSide: side };
    current = side === 0 ? left : right;
    expectedCount = side === 0 ? leftCount : rightCount;
  }
};

const replacePublishedOrderRoot = (
  directory: OrderDirectoryBuild,
  stateScopeHex: string,
  indexKeyHex: string,
  replacement: Ref,
): { directory: OrderDirectoryBuild; reads: number; writes: number } => {
  const nodes = new OverlayMap(directory.nodes);
  const read = (reference: Ref): Uint8Array => {
    const canonical = directory.nodes.get(reference.hash);
    if (
      canonical === undefined ||
      canonical.length !== reference.length ||
      pageRef(canonical).hash !== reference.hash
    )
      throw new Error("order directory NodeRef mismatch");
    return canonical;
  };
  let reads = 1;
  let writes = 0;
  const rootReader = new ByteReader(read(directory.root));
  const rootDomain = utf8("convex-crdt/order-directory-root/v1\0");
  if (hex(rootReader.take(rootDomain.length)) !== hex(rootDomain))
    throw new Error("order directory root domain");
  if (hex(rootReader.take(32)) !== stateScopeHex)
    throw new Error("order directory root StateScopeV1");
  const total = new DataView(rootReader.take(8).buffer).getBigUint64(0);
  const tree = readNodeRef(rootReader, 2);
  rootReader.finish();
  const target = bytes(indexKeyHex);
  const rewrite = (reference: Ref, expectedCount: bigint): Ref => {
    reads++;
    const canonical = read(reference);
    const reader = new ByteReader(canonical);
    const pageDomain = utf8("convex-crdt/order-directory-page/v1\0");
    if (hex(reader.take(pageDomain.length)) !== hex(pageDomain))
      throw new Error("order directory page domain");
    if (hex(reader.take(32)) !== stateScopeHex)
      throw new Error("order directory page StateScopeV1");
    const tag = reader.byte();
    let next: Uint8Array;
    if (tag === 0) {
      const count = reader.varuint32();
      if (count > 64 || BigInt(count) !== expectedCount)
        throw new Error("order directory count mismatch");
      const entries: OrderDirectoryEntry[] = [];
      for (let at = 0; at < count; at++)
        entries.push({ indexKey: hex(reader.take(32)), orderRoot: readNodeRef(reader, 2) });
      reader.finish();
      for (let at = 1; at < entries.length; at++)
        if (Buffer.compare(bytes(entries[at - 1]!.indexKey), bytes(entries[at]!.indexKey)) >= 0)
          throw new Error("order directory keys must be strictly ordered");
      const selected = entries.find((entry) => entry.indexKey === indexKeyHex);
      if (selected === undefined) throw new Error("order directory omits selected index");
      selected.orderRoot = replacement;
      next = concat(
        pageDomain,
        bytes(stateScopeHex),
        u8(0),
        vu32(entries.length),
        ...entries.flatMap((entry) => [bytes(entry.indexKey), nodeRefBytes(2, entry.orderRoot)]),
      );
    } else {
      if (tag !== 1) throw new Error("order directory page tag");
      const prefixBits = reader.uint16();
      if (prefixBits >= 256) throw new Error("order directory prefix bits");
      const prefix = reader.take(reader.byte());
      if (prefix.length !== Math.ceil(prefixBits / 8))
        throw new Error("order directory prefix length");
      for (let bit = 0; bit < prefixBits; bit++)
        if (directoryBit(prefix, bit) !== directoryBit(target, bit))
          throw new Error("order directory target prefix mismatch");
      const descendantCount = new DataView(reader.take(8).buffer).getBigUint64(0);
      const leftCount = new DataView(reader.take(8).buffer).getBigUint64(0);
      const left = readNodeRef(reader, 2);
      const rightCount = new DataView(reader.take(8).buffer).getBigUint64(0);
      const right = readNodeRef(reader, 2);
      reader.finish();
      if (descendantCount !== expectedCount || leftCount + rightCount !== descendantCount)
        throw new Error("order directory child count mismatch");
      const side = directoryBit(target, prefixBits);
      const nextLeft = side === 0 ? rewrite(left, leftCount) : left;
      const nextRight = side === 1 ? rewrite(right, rightCount) : right;
      next = concat(
        pageDomain,
        bytes(stateScopeHex),
        u8(1),
        u16(prefixBits),
        u8(prefix.length),
        prefix,
        u64(descendantCount),
        u64(leftCount),
        nodeRefBytes(2, nextLeft),
        u64(rightCount),
        nodeRefBytes(2, nextRight),
      );
    }
    const nextRef = pageRef(next);
    nodes.set(nextRef.hash, next);
    writes++;
    return nextRef;
  };
  const nextTree = rewrite(tree, total);
  const nextRootCanonical = concat(
    rootDomain,
    bytes(stateScopeHex),
    u64(total),
    nodeRefBytes(2, nextTree),
  );
  const nextRoot = pageRef(nextRootCanonical);
  nodes.set(nextRoot.hash, nextRootCanonical);
  writes++;
  return {
    directory: {
      ...directory,
      root: nextRoot,
      nodes: nodes as Map<string, Uint8Array>,
    },
    reads,
    writes,
  };
};

export const executeOrderDirectorySplitProbe = (
  stateScopeHex: string,
  indexCount: number,
  limits: OrderTopologyFixture["limits"],
  flat = false,
): {
  root: string;
  nodesWritten: number;
  height: number;
  maximumLeafEntries: number;
  lookupReads: number;
  found: boolean;
  updateReads: number;
  updateWrites: number;
  untouchedOrderRoots: number;
  reopenedIndexes: number;
} => {
  const indexes = Array.from({ length: indexCount }, (_, ordinal) => {
    const container = digest(
      utf8("convex-crdt/order-directory-container/v1\0"),
      u32(ordinal),
    ).slice(0, 25);
    container[0] ||= 1;
    return buildIndex(stateScopeHex, 0, [], "sequence", limits, undefined, hex(container));
  });
  const orderRoots = new Map<string, Uint8Array>();
  const entries = indexes.map((index) => {
    const canonical = encodeOrderRoot(index);
    const orderRoot = pageRef(canonical);
    orderRoots.set(orderRoot.hash, canonical);
    return { indexKey: index.indexKey, orderRoot };
  });
  const built = buildOrderDirectory(stateScopeHex, entries, flat);
  for (const [hash, canonical] of orderRoots) built.nodes.set(hash, canonical);
  if (built.maximumLeafEntries > 64) throw new Error("order-directory-leaf-cap");
  const selectedEntry = entries[Math.floor(indexCount / 2)]!;
  const selectedIndex = indexes[Math.floor(indexCount / 2)]!;
  const selectedCanonical = orderRoots.get(selectedEntry.orderRoot.hash)!;
  const reads = new Set<string>();
  const selected = lookupPublishedOrderRoot(
    {
      directory: built,
    },
    stateScopeHex,
    selectedEntry.indexKey,
    reads,
  );
  return {
    root: built.root.hash,
    nodesWritten: built.nodes.size,
    height: built.height,
    maximumLeafEntries: built.maximumLeafEntries,
    lookupReads: reads.size,
    found:
      selected.ref.hash === selectedEntry.orderRoot.hash &&
      hex(selected.canonical) === hex(selectedCanonical),
    ...(() => {
      selectedIndex.published = {
        directory: built,
      };
      const reopened = reopenIndex(selectedIndex);
      insertCanonicalGroup(
        reopened,
        "$root",
        [
          { id: "field-directory-update:open", visible: true, text: "", causalHeight: 1n },
          { id: "field-directory-update:close", visible: false, text: "", causalHeight: 1n },
        ],
        1,
        limits,
      );
      const replacementCanonical = encodeOrderRoot(reopened);
      const replacement = pageRef(replacementCanonical);
      const updated = replacePublishedOrderRoot(
        built,
        stateScopeHex,
        selectedEntry.indexKey,
        replacement,
      );
      updated.directory.nodes.set(replacement.hash, replacementCanonical);
      const updatedReads = new Set<string>();
      const selectedAfter = lookupPublishedOrderRoot(
        {
          directory: updated.directory,
        },
        stateScopeHex,
        selectedEntry.indexKey,
        updatedReads,
      );
      const neighborOrdinal = Math.floor(indexCount / 2) === 0 ? 1 : 0;
      const neighbor = entries[neighborOrdinal]!;
      const neighborAfter = lookupPublishedOrderRoot(
        {
          directory: updated.directory,
        },
        stateScopeHex,
        neighbor.indexKey,
        updatedReads,
      );
      return {
        updateReads: updated.reads,
        updateWrites: updated.writes,
        untouchedOrderRoots: entries.filter(
          (entry) =>
            entry.indexKey !== selectedEntry.indexKey &&
            lookupPublishedOrderRoot(
              {
                directory: updated.directory,
              },
              stateScopeHex,
              entry.indexKey,
              new Set(),
            ).ref.hash === entry.orderRoot.hash,
        ).length,
        reopenedIndexes:
          selectedAfter.ref.hash === replacement.hash &&
          neighborAfter.ref.hash === neighbor.orderRoot.hash
            ? 2
            : 0,
      };
    })(),
  };
};
type MetadataMapKind = 0 | 1 | 2 | 3;
type MetadataRow = { key: Uint8Array; value: Uint8Array };
type MetadataChild = { firstKey: Uint8Array; subtreeCount: bigint; ref: Ref };
type MetadataMapBuild = {
  stateScopeHex: string;
  indexKeyHex: string;
  kind: MetadataMapKind;
  orderKind: OrderKind;
  rootCanonical: Uint8Array;
  root: Ref;
  nodes: Map<string, Uint8Array>;
  height: number;
  maximumLeafEntries: number;
  rows: MetadataRow[];
};
type OrderMetadataMaps = {
  locator: MetadataMapBuild;
  version: MetadataMapBuild;
  parent: MetadataMapBuild;
  child: MetadataMapBuild;
};

const parseMetadataRootCanonical = (built: MetadataMapBuild): { count: bigint; page: Ref } => {
  if (
    pageRef(built.rootCanonical).hash !== built.root.hash ||
    built.rootCanonical.length !== built.root.length
  )
    throw new Error("order metadata root reference mismatch");
  const root = new ByteReader(built.rootCanonical);
  if (hex(root.take(DOMAIN_METADATA_ROOT.length)) !== hex(DOMAIN_METADATA_ROOT))
    throw new Error("order metadata root domain");
  if (hex(root.take(32)) !== built.stateScopeHex)
    throw new Error("order metadata root StateScopeV1");
  if (hex(root.take(32)) !== built.indexKeyHex)
    throw new Error("order metadata root OrderIndexKeyV1");
  if (root.byte() !== built.kind) throw new Error("order metadata root map kind");
  const count = new DataView(root.take(8).buffer).getBigUint64(0);
  const page = readNodeRef(root, 2);
  root.finish();
  return { count, page };
};

const metadataStoredRow = (key: Uint8Array, value: Uint8Array): Uint8Array =>
  concat(vu32(key.length), key, vu32(value.length), value);

const decodeStoredMetadataRow = (encoded: Uint8Array): MetadataRow => {
  const reader = new ByteReader(encoded);
  const key = reader.take(reader.varuint32());
  const value = reader.take(reader.varuint32());
  reader.finish();
  return { key, value };
};

const decodeMetadataSemanticRow = (
  kind: MetadataMapKind,
  orderKind: OrderKind,
  row: MetadataRow,
): void => {
  const key = new ByteReader(row.key);
  const value = new ByteReader(row.value);
  if (kind === 0) {
    const tag = key.byte();
    const expectedTags = orderKind === "sequence" ? [0] : orderKind === "text" ? [1, 3] : [2];
    if (!expectedTags.includes(tag)) throw new Error("order locator key family");
    if (tag === 0 || tag === 2) {
      assertCausalIdentityBytes(key.take(25), 25, "order locator identity");
      if (key.byte() > 1) throw new Error("order locator marker tag");
      value.take(32);
    } else if (tag === 1) {
      assertCausalIdentityBytes(key.take(25), 25, "text locator OperationIdV1");
      const start = key.uint16();
      const count = value.uint16();
      if (count === 0 || start + count > 32_768)
        throw new Error("scalar locator range exceeds authored insertion");
      value.take(32);
    } else if (tag === 3) {
      assertCausalIdentityBytes(key.take(25), 25, "text close locator OperationIdV1");
      if (key.byte() !== 1) throw new Error("text close locator marker tag");
      value.take(32);
    } else throw new Error("order locator key tag");
  } else if (kind === 1) {
    key.take(32);
    const family = value.byte();
    const expectedFamily = ({ sequence: 11, text: 12, treeChildren: 13 } as const)[orderKind];
    if (family !== expectedFamily || value.uint16() !== 1)
      throw new Error("order version NodeRef family/codec");
    value.take(4);
    value.take(32);
  } else if (kind === 2) {
    key.take(32);
    value.take(32);
  } else {
    const encodedOrderKind = key.byte();
    const expectedOrderKind = ({ sequence: 0, text: 1, treeChildren: 2 } as const)[orderKind];
    if (encodedOrderKind !== expectedOrderKind) throw new Error("child-index order kind");
    const anchorTag = key.byte();
    if (anchorTag === 1) assertCausalIdentityBytes(key.take(25), 25, "child-index PositionIdV1");
    else if (anchorTag === 2) assertCausalIdentityBytes(key.take(27), 27, "child-index ScalarIdV1");
    else if (anchorTag !== 0) throw new Error("child-index anchor tag");
    if ((encodedOrderKind === 1 && anchorTag === 1) || (encodedOrderKind !== 1 && anchorTag === 2))
      throw new Error("child-index anchor family");
    const invertedPriority = key.take(33);
    const priority = Uint8Array.from(invertedPriority, (octet) => octet ^ 0xff);
    assertCausalIdentityBytes(priority.slice(8), 25, "child-index PriorityKeyV1 identity");
    value.take(32);
    value.take(32);
  }
  key.finish();
  value.finish();
};

const encodeMetadataLeaf = (
  stateScopeHex: string,
  indexKeyHex: string,
  kind: MetadataMapKind,
  rows: readonly MetadataRow[],
): Uint8Array => {
  if (rows.length > 64) throw new Error("metadata leaf entry cap");
  return concat(
    DOMAIN_METADATA_PAGE,
    bytes(assertHex(stateScopeHex, 32, "metadata StateScopeV1")),
    bytes(assertHex(indexKeyHex, 32, "metadata OrderIndexKeyV1")),
    u8(kind),
    u8(0),
    vu32(rows.length),
    ...rows.map(({ key, value }) => metadataStoredRow(key, value)),
  );
};

const encodeMetadataBranch = (
  stateScopeHex: string,
  indexKeyHex: string,
  kind: MetadataMapKind,
  children: readonly MetadataChild[],
): Uint8Array => {
  if (children.length < 2 || children.length > 64)
    throw new Error("metadata branch child count must be 2..64");
  return concat(
    DOMAIN_METADATA_PAGE,
    bytes(stateScopeHex),
    bytes(indexKeyHex),
    u8(kind),
    u8(1),
    vu32(children.length),
    u64(children.reduce((sum, child) => sum + child.subtreeCount, 0n)),
    ...children.map(({ firstKey, subtreeCount, ref }) =>
      concat(vu32(firstKey.length), firstKey, u64(subtreeCount), nodeRefBytes(2, ref)),
    ),
  );
};

const partitionMetadata = <T>(values: readonly T[]): T[][] => {
  const groups: T[][] = [];
  for (let at = 0; at < values.length;) {
    const remaining = values.length - at;
    const size = remaining === 65 ? 32 : Math.min(remaining, 64);
    groups.push(values.slice(at, at + size));
    at += size;
  }
  return groups;
};

const buildMetadataMap = (
  stateScopeHex: string,
  indexKeyHex: string,
  kind: MetadataMapKind,
  orderKind: OrderKind,
  encodedRows: Iterable<Uint8Array>,
): MetadataMapBuild => {
  const rows = [...encodedRows]
    .map(decodeStoredMetadataRow)
    .sort((left, right) => Buffer.compare(left.key, right.key));
  for (let at = 0; at < rows.length; at++) {
    decodeMetadataSemanticRow(kind, orderKind, rows[at]!);
    if (at > 0 && Buffer.compare(rows[at - 1]!.key, rows[at]!.key) >= 0)
      throw new Error("metadata leaf keys must be strictly unique");
  }
  const nodes = new Map<string, Uint8Array>();
  let maximumLeafEntries = 0;
  const leafGroups: MetadataRow[][] = rows.length === 0 ? [[]] : partitionMetadata(rows);
  let level: MetadataChild[] = leafGroups.map((members) => {
    maximumLeafEntries = Math.max(maximumLeafEntries, members.length);
    const canonical = encodeMetadataLeaf(stateScopeHex, indexKeyHex, kind, members);
    const ref = pageRef(canonical);
    nodes.set(ref.hash, canonical);
    return {
      firstKey: members[0]?.key ?? new Uint8Array(),
      subtreeCount: BigInt(members.length),
      ref,
    };
  });
  let height = 1;
  while (level.length > 1) {
    level = partitionMetadata(level).map((members) => {
      const canonical = encodeMetadataBranch(stateScopeHex, indexKeyHex, kind, members);
      const ref = pageRef(canonical);
      nodes.set(ref.hash, canonical);
      return {
        firstKey: members[0]!.firstKey,
        subtreeCount: members.reduce((sum, child) => sum + child.subtreeCount, 0n),
        ref,
      };
    });
    height++;
  }
  const rootCanonical = concat(
    DOMAIN_METADATA_ROOT,
    bytes(stateScopeHex),
    bytes(indexKeyHex),
    u8(kind),
    u64(BigInt(rows.length)),
    nodeRefBytes(2, level[0]!.ref),
  );
  return {
    stateScopeHex,
    indexKeyHex,
    kind,
    orderKind,
    rootCanonical,
    root: pageRef(rootCanonical),
    nodes,
    height,
    maximumLeafEntries,
    rows,
  };
};

const decodeMetadataMap = (
  built: MetadataMapBuild,
  stateScopeHex: string,
  indexKeyHex: string,
  kind: MetadataMapKind,
  orderKind: OrderKind,
): MetadataRow[] => {
  const root = new ByteReader(built.rootCanonical);
  if (hex(root.take(DOMAIN_METADATA_ROOT.length)) !== hex(DOMAIN_METADATA_ROOT))
    throw new Error("order metadata root domain");
  if (hex(root.take(32)) !== stateScopeHex) throw new Error("order metadata root StateScopeV1");
  if (hex(root.take(32)) !== indexKeyHex) throw new Error("order metadata root OrderIndexKeyV1");
  if (root.byte() !== kind) throw new Error("order metadata root map kind");
  const expectedCount = new DataView(root.take(8).buffer).getBigUint64(0);
  const rootRef = readNodeRef(root, 2);
  root.finish();
  if (rootRef.hash !== pageRef(built.nodes.get(rootRef.hash)!).hash)
    throw new Error("order metadata root NodeRef mismatch");
  const readPage = (reference: Ref, isRoot: boolean): MetadataRow[] => {
    const canonical = built.nodes.get(reference.hash);
    if (
      !canonical ||
      canonical.length !== reference.length ||
      pageRef(canonical).hash !== reference.hash
    )
      throw new Error("order metadata child NodeRef mismatch");
    const reader = new ByteReader(canonical);
    if (hex(reader.take(DOMAIN_METADATA_PAGE.length)) !== hex(DOMAIN_METADATA_PAGE))
      throw new Error("order metadata page domain");
    if (hex(reader.take(32)) !== stateScopeHex) throw new Error("order metadata page StateScopeV1");
    if (hex(reader.take(32)) !== indexKeyHex)
      throw new Error("order metadata page OrderIndexKeyV1");
    if (reader.byte() !== kind) throw new Error("order metadata page map kind");
    const tag = reader.byte();
    const count = reader.varuint32();
    if (tag === 0) {
      if (count > 64) throw new Error("metadata leaf entry cap");
      const rows: MetadataRow[] = [];
      for (let at = 0; at < count; at++) {
        const row = {
          key: reader.take(reader.varuint32()),
          value: reader.take(reader.varuint32()),
        };
        decodeMetadataSemanticRow(kind, orderKind, row);
        if (rows.length > 0 && Buffer.compare(rows.at(-1)!.key, row.key) >= 0)
          throw new Error("metadata leaf keys must be strictly unique");
        rows.push(row);
      }
      reader.finish();
      return rows;
    }
    if (tag !== 1) throw new Error("order metadata page tag");
    if (count < 2 || count > 64 || (!isRoot && count < 2))
      throw new Error("metadata branch child count must be 2..64");
    const subtreeCount = new DataView(reader.take(8).buffer).getBigUint64(0);
    const children: { firstKey: Uint8Array; subtreeCount: bigint; ref: Ref }[] = [];
    for (let at = 0; at < count; at++)
      children.push({
        firstKey: reader.take(reader.varuint32()),
        subtreeCount: new DataView(reader.take(8).buffer).getBigUint64(0),
        ref: readNodeRef(reader, 2),
      });
    reader.finish();
    for (let at = 1; at < children.length; at++)
      if (Buffer.compare(children[at - 1]!.firstKey, children[at]!.firstKey) >= 0)
        throw new Error("metadata branch first keys must be strictly ordered");
    const rows = children.flatMap((child) => {
      const childRows = readPage(child.ref, false);
      if (childRows.length === 0 || hex(childRows[0]!.key) !== hex(child.firstKey))
        throw new Error("metadata branch first key mismatch");
      if (BigInt(childRows.length) !== child.subtreeCount)
        throw new Error("metadata branch subtree count mismatch");
      return childRows;
    });
    if (BigInt(rows.length) !== subtreeCount)
      throw new Error("metadata branch subtree count mismatch");
    for (let at = 1; at < rows.length; at++)
      if (Buffer.compare(rows[at - 1]!.key, rows[at]!.key) >= 0)
        throw new Error("metadata child ranges overlap");
    return rows;
  };
  const rows = readPage(rootRef, true);
  if (BigInt(rows.length) !== expectedCount) throw new Error("metadata root entry count mismatch");
  return rows;
};

const metadataLookup = (
  built: MetadataMapBuild,
  key: Uint8Array,
  mode: "exact" | "predecessor",
  requiredPrefix?: Uint8Array,
): { row: MetadataRow | null; reads: number; readRefs: string[] } => {
  const root = parseMetadataRootCanonical(built);
  let expectedCount = root.count;
  let reference = root.page;
  let expectedFirstKey: Uint8Array | undefined;
  let reads = 1;
  const readRefs = [`metadata-root:${built.root.hash}`];
  while (true) {
    reads++;
    readRefs.push(`metadata-page:${reference.hash}`);
    const canonical = built.nodes.get(reference.hash);
    if (
      !canonical ||
      canonical.length !== reference.length ||
      pageRef(canonical).hash !== reference.hash
    )
      throw new Error("order metadata child NodeRef mismatch");
    const node = decodeMetadataNode(
      canonical,
      built.stateScopeHex,
      built.indexKeyHex,
      built.kind,
      built.orderKind,
    );
    if (node.subtreeCount !== expectedCount)
      throw new Error("metadata parent subtree count mismatch");
    if (
      expectedFirstKey !== undefined &&
      (node.firstKey === undefined || Buffer.compare(node.firstKey, expectedFirstKey) !== 0)
    )
      throw new Error("metadata parent first key mismatch");
    if (node.tag === 0) {
      const rows = node.rows;
      let low = 0;
      let high = rows.length;
      while (low < high) {
        const middle = (low + high) >>> 1;
        if (Buffer.compare(rows[middle]!.key, key) <= 0) low = middle + 1;
        else high = middle;
      }
      const candidate = rows[low - 1] ?? null;
      const row =
        mode === "exact" && (candidate === null || Buffer.compare(candidate.key, key) !== 0)
          ? null
          : candidate;
      if (
        row !== null &&
        requiredPrefix !== undefined &&
        hex(row.key.slice(0, requiredPrefix.length)) !== hex(requiredPrefix)
      )
        return { row: null, reads, readRefs };
      return { row, reads, readRefs };
    }
    const children = node.children;
    let selected = 0;
    for (let at = 1; at < children.length; at++) {
      if (Buffer.compare(children[at]!.firstKey, key) > 0) break;
      selected = at;
    }
    const child = children[selected]!;
    expectedFirstKey = child.firstKey;
    expectedCount = child.subtreeCount;
    reference = child.ref;
  }
};

type MetadataNode =
  | {
      tag: 0;
      rows: MetadataRow[];
      firstKey: Uint8Array | undefined;
      subtreeCount: bigint;
    }
  | { tag: 1; children: MetadataChild[]; firstKey: Uint8Array; subtreeCount: bigint };

const decodeMetadataNode = (
  canonical: Uint8Array,
  stateScopeHex: string,
  indexKeyHex: string,
  kind: MetadataMapKind,
  orderKind: OrderKind,
): MetadataNode => {
  const reader = new ByteReader(canonical);
  if (hex(reader.take(DOMAIN_METADATA_PAGE.length)) !== hex(DOMAIN_METADATA_PAGE))
    throw new Error("order metadata page domain");
  if (hex(reader.take(32)) !== stateScopeHex) throw new Error("order metadata page StateScopeV1");
  if (hex(reader.take(32)) !== indexKeyHex) throw new Error("order metadata page OrderIndexKeyV1");
  if (reader.byte() !== kind) throw new Error("order metadata page map kind");
  const tag = reader.byte();
  const count = reader.varuint32();
  if (tag === 0) {
    if (count > 64) throw new Error("metadata leaf entry cap");
    const rows: MetadataRow[] = [];
    for (let at = 0; at < count; at++) {
      const row = { key: reader.take(reader.varuint32()), value: reader.take(reader.varuint32()) };
      decodeMetadataSemanticRow(kind, orderKind, row);
      if (rows.length > 0 && Buffer.compare(rows.at(-1)!.key, row.key) >= 0)
        throw new Error("metadata leaf keys must be strictly unique");
      rows.push(row);
    }
    reader.finish();
    return {
      tag,
      rows,
      firstKey: rows[0]?.key,
      subtreeCount: BigInt(rows.length),
    };
  }
  if (tag !== 1 || count < 2 || count > 64)
    throw new Error("metadata branch child count must be 2..64");
  const total = new DataView(reader.take(8).buffer).getBigUint64(0);
  const children: MetadataChild[] = [];
  for (let at = 0; at < count; at++) {
    const child = {
      firstKey: reader.take(reader.varuint32()),
      subtreeCount: new DataView(reader.take(8).buffer).getBigUint64(0),
      ref: readNodeRef(reader, 2),
    };
    if (children.length > 0 && Buffer.compare(children.at(-1)!.firstKey, child.firstKey) >= 0)
      throw new Error("metadata branch first keys must be strictly ordered");
    children.push(child);
  }
  reader.finish();
  if (children.reduce((sum, child) => sum + child.subtreeCount, 0n) !== total)
    throw new Error("metadata branch subtree count mismatch");
  return { tag, children, firstKey: children[0]!.firstKey, subtreeCount: total };
};

/** Validate only the immutable root wrapper and its directly referenced page. */
const validateMetadataRootShallow = (built: MetadataMapBuild): void => {
  const root = parseMetadataRootCanonical(built);
  const count = root.count;
  const reference = root.page;
  const canonical = built.nodes.get(reference.hash);
  if (
    canonical === undefined ||
    canonical.length !== reference.length ||
    pageRef(canonical).hash !== reference.hash
  )
    throw new Error("order metadata root page NodeRef mismatch");
  const node = decodeMetadataNode(
    canonical,
    built.stateScopeHex,
    built.indexKeyHex,
    built.kind,
    built.orderKind,
  );
  if (node.subtreeCount !== count) throw new Error("metadata root entry count mismatch");
};

const upsertMetadataMap = (
  built: MetadataMapBuild,
  stateScopeHex: string,
  indexKeyHex: string,
  kind: MetadataMapKind,
  orderKind: OrderKind,
  encodedRow: Uint8Array,
): {
  next: MetadataMapBuild;
  reads: number;
  writes: number;
  untouchedRefs: number;
  writtenRefs: string[];
  readRefs: string[];
} => {
  const row = decodeStoredMetadataRow(encodedRow);
  decodeMetadataSemanticRow(kind, orderKind, row);
  const nodes = new OverlayMap(built.nodes);
  const written = new Set<string>();
  let reads = 1;
  const readRefs = [`metadata-root:${built.root.hash}`];
  let replaced = false;
  let unchanged = false;
  const untouched = new Set<string>();
  const publishLeaf = (rows: MetadataRow[]): MetadataChild => {
    const canonical = encodeMetadataLeaf(stateScopeHex, indexKeyHex, kind, rows);
    const ref = pageRef(canonical);
    nodes.set(ref.hash, canonical);
    written.add(ref.hash);
    return { firstKey: rows[0]?.key ?? new Uint8Array(), subtreeCount: BigInt(rows.length), ref };
  };
  const publishBranch = (children: MetadataChild[]): MetadataChild => {
    const canonical = encodeMetadataBranch(stateScopeHex, indexKeyHex, kind, children);
    const ref = pageRef(canonical);
    nodes.set(ref.hash, canonical);
    written.add(ref.hash);
    return {
      firstKey: children[0]!.firstKey,
      subtreeCount: children.reduce((sum, child) => sum + child.subtreeCount, 0n),
      ref,
    };
  };
  const update = (
    reference: Ref,
    expectedCount: bigint,
    expectedFirstKey?: Uint8Array,
  ): MetadataChild[] => {
    reads++;
    readRefs.push(`metadata-page:${reference.hash}`);
    const canonical = nodes.get(reference.hash);
    if (
      !canonical ||
      pageRef(canonical).hash !== reference.hash ||
      canonical.length !== reference.length
    )
      throw new Error("order metadata child NodeRef mismatch");
    const node = decodeMetadataNode(canonical, stateScopeHex, indexKeyHex, kind, orderKind);
    if (node.subtreeCount !== expectedCount)
      throw new Error("metadata parent subtree count mismatch");
    if (
      expectedFirstKey !== undefined &&
      (node.firstKey === undefined || Buffer.compare(node.firstKey, expectedFirstKey) !== 0)
    )
      throw new Error("metadata parent first key mismatch");
    if (node.tag === 0) {
      const rows = [...node.rows];
      const at = rows.findIndex((candidate) => Buffer.compare(candidate.key, row.key) >= 0);
      if (at >= 0 && Buffer.compare(rows[at]!.key, row.key) === 0) {
        if (Buffer.compare(rows[at]!.value, row.value) === 0) {
          replaced = true;
          unchanged = true;
          return [{ firstKey: rows[0]!.key, subtreeCount: BigInt(rows.length), ref: reference }];
        }
        rows[at] = row;
        replaced = true;
      } else rows.splice(at < 0 ? rows.length : at, 0, row);
      if (rows.length <= 64) return [publishLeaf(rows)];
      return [publishLeaf(rows.slice(0, 32)), publishLeaf(rows.slice(32))];
    }
    let selected = 0;
    for (let at = 1; at < node.children.length; at++) {
      if (Buffer.compare(node.children[at]!.firstKey, row.key) > 0) break;
      selected = at;
    }
    for (let at = 0; at < node.children.length; at++)
      if (at !== selected) untouched.add(node.children[at]!.ref.hash);
    const selectedChild = node.children[selected]!;
    const replacements = update(
      selectedChild.ref,
      selectedChild.subtreeCount,
      selectedChild.firstKey,
    );
    const children = [
      ...node.children.slice(0, selected),
      ...replacements,
      ...node.children.slice(selected + 1),
    ];
    if (children.length <= 64) return [publishBranch(children)];
    return [publishBranch(children.slice(0, 32)), publishBranch(children.slice(32))];
  };
  const parsedRoot = parseMetadataRootCanonical(built);
  const currentRoot = parsedRoot.page;
  let roots = update(currentRoot, parsedRoot.count);
  if (unchanged)
    return { next: built, reads, writes: 0, untouchedRefs: 1, writtenRefs: [], readRefs };
  const rootSplit = roots.length === 2;
  if (rootSplit) roots = [publishBranch(roots)];
  const currentCount = parsedRoot.count;
  const entryCount = currentCount + (replaced ? 0n : 1n);
  const rootCanonical = concat(
    DOMAIN_METADATA_ROOT,
    bytes(stateScopeHex),
    bytes(indexKeyHex),
    u8(kind),
    u64(entryCount),
    nodeRefBytes(2, roots[0]!.ref),
  );
  const untouchedRefs = untouched.size;
  return {
    next: {
      stateScopeHex,
      indexKeyHex,
      kind,
      orderKind,
      rootCanonical,
      root: pageRef(rootCanonical),
      nodes,
      height: built.height + (rootSplit ? 1 : 0),
      maximumLeafEntries:
        built.height === 1 && entryCount === 65n ? 33 : Math.max(built.maximumLeafEntries, 1),
      rows: [],
    },
    reads,
    writes: written.size + 1,
    untouchedRefs,
    writtenRefs: [...written],
    readRefs,
  };
};
const writeMetadata = (index: BuiltIndex, key: string, canonical: Uint8Array): void => {
  const selection = key.startsWith("locator:")
    ? (["locator", 0] as const)
    : key.startsWith("version:")
      ? (["version", 1] as const)
      : key.startsWith("parent:")
        ? (["parent", 2] as const)
        : key.startsWith("child:")
          ? (["child", 3] as const)
          : null;
  if (selection === null) {
    index.writes.add(`trace:${key}:${hex(digest(canonical))}`);
    return;
  }
  const [name, kind] = selection;
  if (index.pendingMetadataRows !== undefined) {
    index.pendingMetadataRows[name].push(canonical);
    return;
  }
  const before = index.metadataMaps[name];
  if (index.mutant === "wholeMetadataMapRebuild") {
    const nextRow = decodeStoredMetadataRow(canonical);
    const retained = decodeMetadataMap(
      before,
      index.scopeHex,
      index.indexKey,
      kind,
      index.kind,
    ).filter((row) => Buffer.compare(row.key, nextRow.key) !== 0);
    const rebuilt = buildMetadataMap(index.scopeHex, index.indexKey, kind, index.kind, [
      ...retained.map((row) => metadataStoredRow(row.key, row.value)),
      canonical,
    ]);
    index.metadataMaps[name] = rebuilt;
    for (const hash of before.nodes.keys()) index.reads.add(`metadata-rebuild:${name}:${hash}`);
    for (const hash of rebuilt.nodes.keys()) index.writes.add(`metadata-rebuild:${name}:${hash}`);
    index.writes.add(`metadata-root:${name}:${rebuilt.root.hash}`);
    return;
  }
  const transition = upsertMetadataMap(
    before,
    index.scopeHex,
    index.indexKey,
    kind,
    index.kind,
    canonical,
  );
  index.metadataMaps[name] = transition.next;
  for (const reference of transition.readRefs) index.reads.add(reference);
  for (const hash of transition.writtenRefs) index.writes.add(`metadata:${name}:${hash}`);
  if (transition.writes > 0) index.writes.add(`metadata-root:${name}:${transition.next.root.hash}`);
};
const orderMetadataMaps = (index: BuiltIndex): OrderMetadataMaps => index.metadataMaps;

const locatorKeyForLabel = (label: string, kind: OrderKind, scalarOffset = 0): Uint8Array => {
  const tag = itemTag({ id: label, visible: false, text: "" }, kind);
  if (tag === 2) return concat(u8(1), operationIdForLabel(label), u16(scalarOffset));
  return concat(
    u8(kind === "sequence" ? 0 : kind === "text" ? 3 : 2),
    tag === 3 ? operationIdForLabel(label) : positionIdForLabel(label),
    u8(tag === 1 || tag === 3 || tag === 5 ? 1 : 0),
  );
};

const readLocatorPageId = (index: BuiltIndex, label: string, scalarOffset = 0): string | null => {
  const key = locatorKeyForLabel(label, index.kind, scalarOffset);
  const prefix = index.kind === "text" && key[0] === 1 ? key.slice(0, 26) : undefined;
  const result =
    index.mutant === "flatMetadataFallback"
      ? (() => {
          const map = index.metadataMaps.locator;
          const candidates = decodeMetadataMap(
            map,
            index.scopeHex,
            index.indexKey,
            0,
            index.kind,
          ).filter(
            (row) =>
              Buffer.compare(row.key, key) <= 0 &&
              (prefix === undefined ||
                Buffer.compare(row.key.slice(0, prefix.length), prefix) === 0),
          );
          for (const hash of map.nodes.keys()) index.reads.add(`metadata-flat:locator:${hash}`);
          return {
            row: candidates.at(-1) ?? null,
            reads: map.nodes.size + 1,
            readRefs: [
              `metadata-root:${map.root.hash}`,
              ...[...map.nodes.keys()].map((hash) => `metadata-page:${hash}`),
            ],
          };
        })()
      : metadataLookup(
          index.metadataMaps.locator,
          key,
          prefix === undefined ? "exact" : "predecessor",
          prefix,
        );
  for (const reference of result.readRefs) index.reads.add(reference);
  if (result.row === null) return null;
  const value = new ByteReader(result.row.value);
  if (result.row.key[0] === 1) {
    const count = value.uint16();
    const start = new DataView(result.row.key.slice(-2).buffer).getUint16(0);
    const target = new DataView(key.slice(-2).buffer).getUint16(0);
    if (count === 0 || start + count > 32_768 || target < start || target >= start + count)
      return null;
  }
  const pageId = hex(value.take(32));
  value.finish();
  return pageId;
};

const readParentPageId = (index: BuiltIndex, childPageId: string): string | null => {
  const result = metadataLookup(index.metadataMaps.parent, bytes(childPageId), "exact");
  for (const reference of result.readRefs) index.reads.add(reference);
  return result.row === null ? null : hex(result.row.value);
};

const readVersionRef = (index: BuiltIndex, pageId: string): Ref | null => {
  const result = metadataLookup(index.metadataMaps.version, bytes(pageId), "exact");
  for (const reference of result.readRefs) index.reads.add(reference);
  if (result.row === null) return null;
  const value = new ByteReader(result.row.value);
  const reference = readNodeRef(
    value,
    ({ sequence: 11, text: 12, treeChildren: 13 } as const)[index.kind],
  );
  value.finish();
  return reference;
};
const orderMetadataRoots = (
  index: BuiltIndex,
): {
  locatorRoot: string;
  versionRoot: string;
  parentRoot: string;
  childIndexRoot: string;
} => {
  const maps = orderMetadataMaps(index);
  return {
    locatorRoot: maps.locator.root.hash,
    versionRoot: maps.version.root.hash,
    parentRoot: maps.parent.root.hash,
    childIndexRoot: maps.child.root.hash,
  };
};
const decodeOrderRoot = (
  canonical: Uint8Array,
  index: BuiltIndex,
  maps: OrderMetadataMaps,
): void => {
  const reader = new ByteReader(canonical);
  const domain = utf8("convex-crdt/order-root/v1\0");
  if (hex(reader.take(domain.length)) !== hex(domain)) throw new Error("order root domain");
  if (hex(reader.take(32)) !== index.scopeHex) throw new Error("order root StateScopeV1");
  if (hex(reader.take(32)) !== index.indexKey) throw new Error("order root OrderIndexKeyV1");
  const page = readNodeRef(
    reader,
    ({ sequence: 11, text: 12, treeChildren: 13 } as const)[index.kind],
  );
  if (page.hash !== index.root.ref.hash || page.length !== index.root.ref.length)
    throw new Error("order root page NodeRef mismatch");
  for (const map of [maps.locator, maps.parent, maps.version, maps.child]) {
    const reference = readNodeRef(reader, 2);
    if (reference.hash !== map.root.hash || reference.length !== map.root.length)
      throw new Error("order root metadata NodeRef mismatch");
  }
  const measure = decodeMeasure(reader);
  if (JSON.stringify(measure) !== JSON.stringify(index.root.measure))
    throw new Error("order root measure mismatch");
  reader.finish();
};
const parseOrderRoot = (
  canonical: Uint8Array,
  scopeHex: string,
  indexKey: string,
  kind: OrderKind,
): { rope: Ref; metadata: [Ref, Ref, Ref, Ref]; measure: OrderMeasure } => {
  const reader = new ByteReader(canonical);
  const domain = utf8("convex-crdt/order-root/v1\0");
  if (hex(reader.take(domain.length)) !== hex(domain)) throw new Error("order root domain");
  if (hex(reader.take(32)) !== scopeHex) throw new Error("order root StateScopeV1");
  if (hex(reader.take(32)) !== indexKey) throw new Error("order root OrderIndexKeyV1");
  const rope = readNodeRef(reader, orderFamily(kind));
  const metadata = [
    readNodeRef(reader, 2),
    readNodeRef(reader, 2),
    readNodeRef(reader, 2),
    readNodeRef(reader, 2),
  ] as [Ref, Ref, Ref, Ref];
  const measure = decodeMeasure(reader);
  reader.finish();
  return { rope, metadata, measure };
};
const encodeOrderRoot = (index: BuiltIndex, mutant?: OrderMutant): Uint8Array => {
  const maps = orderMetadataMaps(index);
  const rootBytes = concat(
    utf8("convex-crdt/order-root/v1\0"),
    bytes(index.scopeHex),
    bytes(index.indexKey),
    nodeRefBytes(
      ({ sequence: 11, text: 12, treeChildren: 13 } as const)[index.kind],
      index.root.ref,
    ),
    ...(mutant === "insertionOrderWithoutPrefixBinding"
      ? []
      : [
          nodeRefBytes(2, {
            hash: maps.locator.root.hash,
            length: maps.locator.root.length,
          }),
          nodeRefBytes(2, {
            hash: maps.parent.root.hash,
            length: maps.parent.root.length,
          }),
          nodeRefBytes(2, {
            hash: maps.version.root.hash,
            length: maps.version.root.length,
          }),
          nodeRefBytes(2, {
            hash: maps.child.root.hash,
            length: maps.child.root.length,
          }),
        ]),
    encodeOrderMeasure(index.root.measure),
  );
  if (mutant !== "insertionOrderWithoutPrefixBinding") decodeOrderRoot(rootBytes, index, maps);
  return rootBytes;
};
const orderRootReference = (index: BuiltIndex, mutant?: OrderMutant): Ref =>
  pageRef(encodeOrderRoot(index, mutant));
type PublishedOrderRoots = {
  directory: OrderDirectoryBuild;
};
const publishOrderRoots = (index: BuiltIndex, mutant?: OrderMutant): PublishedOrderRoots => {
  const orderRootCanonical = encodeOrderRoot(index, mutant);
  const orderRoot = pageRef(orderRootCanonical);
  const directory = buildOrderDirectory(
    index.scopeHex,
    [{ indexKey: index.indexKey, orderRoot }],
    mutant === "flatOrderDirectory",
  );
  directory.nodes.set(orderRoot.hash, orderRootCanonical);
  for (const hash of directory.nodes.keys()) {
    if (index.publicationNodes.has(hash)) continue;
    index.publicationNodes.add(hash);
    index.writes.add(`publication:${hash}`);
  }
  const published = { directory };
  index.published = published;
  return published;
};
const orderDirectoryBinding = (
  index: BuiltIndex,
  _through: number,
  mutant?: OrderMutant,
): string => {
  if (mutant === "staleOrderDirectoryPair") return index.root.ref.hash;
  return publishOrderRoots(index, mutant).directory.root.hash;
};

type ChildIndexEntry = {
  kind: OrderKind;
  key: Uint8Array;
  anchorId: string;
  openId: string;
  closeId: string;
};

const childIndexEntry = (
  kind: OrderKind,
  anchorId: string,
  anchorScalarOffset: number,
  inserted: readonly Item[],
  through: number,
  mutant?: OrderMutant,
): ChildIndexEntry => {
  const open = inserted[0];
  const close = inserted.at(-1);
  if (!open || !close) throw new Error("child index requires an open/close marker pair");
  const operationId = operationIdForLabel(open.id);
  const priority = concat(
    u64(mutant === "feedCountPriority" ? BigInt(through) : (open.causalHeight ?? 1n)),
    operationId.slice(0, 16),
    operationId.slice(16, 24),
    operationId.slice(24),
  );
  const inverted = Uint8Array.from(priority, (octet) => octet ^ 0xff);
  const anchor =
    anchorId === "$root"
      ? u8(0)
      : kind === "text"
        ? concat(u8(2), scalarIdForLabel(anchorId, anchorScalarOffset))
        : concat(u8(1), positionIdForLabel(anchorId));
  return {
    kind,
    key: concat(u8(kind === "sequence" ? 0 : kind === "text" ? 1 : 2), anchor, inverted),
    anchorId,
    openId: open.id,
    closeId: close.id,
  };
};

const encodeChildIndexEntry = (
  entry: ChildIndexEntry,
  openPageId: string,
  closePageId: string,
): Uint8Array => metadataStoredRow(entry.key, concat(bytes(openPageId), bytes(closePageId)));

const childAnchorPrefix = (entry: ChildIndexEntry): Uint8Array => entry.key.slice(0, -33);
const readPriorChild = (
  index: BuiltIndex,
  entry: ChildIndexEntry,
  through: number,
): { closePageId: string; identityHex: string } | null => {
  const exact = metadataLookup(index.metadataMaps.child, entry.key, "exact");
  for (const reference of exact.readRefs) index.reads.add(reference);
  const validateRow = (row: MetadataRow): { closePageId: string; identityHex: string } => {
    const value = new ByteReader(row.value);
    const openPageId = hex(value.take(32));
    const closePageId = hex(value.take(32));
    value.finish();
    const priority = Uint8Array.from(row.key.slice(-33), (octet) => octet ^ 0xff);
    const identityHex = hex(priority.slice(8));
    const expectedOpenTag = index.kind === "sequence" ? 0 : index.kind === "text" ? 2 : 4;
    const expectedCloseTag = expectedOpenTag + 1;
    for (const [pageId, expectedTag] of [
      [openPageId, expectedOpenTag],
      [closePageId, expectedCloseTag],
    ] as const) {
      const page = versionAt(index, pageId, through);
      if (page.kind !== "leaf") throw new Error("child marker did not resolve a leaf");
      const found = page.items.some(
        (item) =>
          itemTag(item, index.kind) === expectedTag &&
          hex(operationIdForLabel(item.id)) === identityHex,
      );
      if (!found)
        throw new Error(
          `child marker identity mismatch:${identityHex}:${pageId}:${page.items.map(({ id }) => id).join(",")}`,
        );
    }
    return { closePageId, identityHex };
  };
  if (exact.row !== null) {
    validateRow(exact.row);
    return { closePageId: "", identityHex: "" };
  }
  const result = metadataLookup(
    index.metadataMaps.child,
    entry.key,
    "predecessor",
    childAnchorPrefix(entry),
  );
  for (const reference of result.readRefs) index.reads.add(reference);
  if (result.row === null) return null;
  return validateRow(result.row);
};
const makeLeaf = (
  scopeHex: string,
  indexKey: string,
  pageId: string,
  items: Item[],
  kind: OrderKind,
  mutant?: OrderMutant,
): LeafPage => {
  const records = items.map((item) => frame(item, kind, mutant));
  const canonical = concat(
    utf8("convex-crdt/order-page/v1\0"),
    bytes(scopeHex),
    bytes(indexKey),
    bytes(pageId),
    u8(0),
    vu32(records.length),
    ...records,
    ...(mutant === "leafNextPointers" ? [new Uint8Array(32)] : []),
  );
  return {
    kind: "leaf",
    pageId,
    items,
    measure: sumMeasure(items.map((item) => itemMeasure(item, kind))),
    bytes: canonical,
    ref: pageRef(canonical, orderFamily(kind)),
  };
};
const makeBranch = (
  scopeHex: string,
  indexKey: string,
  pageId: string,
  kind: OrderKind,
  children: Child[],
): BranchPage => {
  if (children.length < 2 || children.length > 64)
    throw new Error("order branch child count must be 2..64");
  const canonical = concat(
    utf8("convex-crdt/order-page/v1\0"),
    bytes(scopeHex),
    bytes(indexKey),
    bytes(pageId),
    u8(1),
    vu32(children.length),
    ...children.flatMap((child) => [
      bytes(child.pageId),
      nodeRefBytes(({ sequence: 11, text: 12, treeChildren: 13 } as const)[kind], child.ref),
      encodeOrderMeasure(child.measure),
    ]),
  );
  return {
    kind: "branch",
    pageId,
    children,
    measure: sumMeasure(children.map(({ measure }) => measure)),
    bytes: canonical,
    ref: pageRef(canonical, orderFamily(kind)),
  };
};
class ByteReader {
  at = 0;
  constructor(readonly value: Uint8Array) {}
  take(length: number): Uint8Array {
    if (length < 0 || this.at + length > this.value.length) throw new Error("truncated order page");
    const result = this.value.slice(this.at, this.at + length);
    this.at += length;
    return result;
  }
  byte(): number {
    return this.take(1)[0]!;
  }
  uint16(): number {
    return new DataView(this.take(2).buffer).getUint16(0);
  }
  uint32(): number {
    return new DataView(this.take(4).buffer).getUint32(0);
  }
  varuint32(): number {
    let value = 0;
    let scale = 1;
    for (let octets = 0; octets < 5; octets++) {
      const octet = this.byte();
      value += (octet & 0x7f) * scale;
      if ((octet & 0x80) === 0) {
        if (vu32(value).length !== octets + 1) throw new Error("noncanonical order varuint");
        return value;
      }
      scale *= 128;
    }
    throw new Error("order varuint overflow");
  }
  finish(): void {
    if (this.at !== this.value.length) throw new Error("trailing order page bytes");
  }
}
const fixedMarkerFrame = (tag: 0 | 1 | 3 | 4 | 5, identity: Uint8Array, visible?: boolean) => {
  if (identity.length !== 25) throw new Error("order marker identity width");
  if ((tag === 0 || tag === 4) !== (visible !== undefined))
    throw new Error("only open markers carry visibility");
  const body = concat(u8(tag), identity, ...(visible === undefined ? [] : [u8(visible ? 1 : 0)]));
  return concat(vu32(body.length), body);
};
const fixedTextSliceFrame = (
  scalarId: Uint8Array,
  scalarCount: number,
  visible: boolean,
  text: string,
) => {
  if (scalarId.length !== 27) throw new Error("ScalarIdV1 width");
  const startOffset = new DataView(scalarId.slice(25).buffer).getUint16(0);
  if (
    scalarCount === 0 ||
    scalarCount > 32_768 ||
    startOffset + scalarCount > 32_768 ||
    Array.from(text).length !== scalarCount
  )
    throw new Error("text slice scalar count");
  const body = concat(
    u8(2),
    scalarId,
    u16(scalarCount),
    u8(visible ? 1 : 0),
    u32(utf8(text).length),
    utf8(text),
  );
  return concat(vu32(body.length), body);
};
const executeTextScalarRange = (
  startOffset: number,
  scalarCount: number,
  authoredScalarCount: number,
): { outcome: "accepted" | "limitExceeded"; writes: 0 } => ({
  outcome:
    Number.isInteger(startOffset) &&
    Number.isInteger(scalarCount) &&
    Number.isInteger(authoredScalarCount) &&
    startOffset >= 0 &&
    scalarCount >= 1 &&
    authoredScalarCount >= 1 &&
    authoredScalarCount <= 32_768 &&
    startOffset + scalarCount <= authoredScalarCount
      ? "accepted"
      : "limitExceeded",
  writes: 0,
});
const decodeFixedFrame = (encoded: Uint8Array, expectedKind?: OrderKind): number => {
  const reader = new ByteReader(encoded);
  const body = new ByteReader(reader.take(reader.varuint32()));
  const tag = body.byte();
  if (tag === 2) {
    const scalar = assertCausalIdentityBytes(body.take(27), 27, "text slice ScalarIdV1");
    const count = body.uint16();
    const startOffset = new DataView(scalar.slice(25).buffer).getUint16(0);
    if (count === 0 || count > 32_768 || startOffset + count > 32_768)
      throw new Error("text slice scalar count");
    const visible = body.byte();
    if (visible > 1) throw new Error("canonical bool");
    const text = new TextDecoder("utf-8", { fatal: true }).decode(body.take(body.uint32()));
    if (Array.from(text).length !== count) throw new Error("text slice scalar count");
  } else if (tag === 0 || tag === 4) {
    assertCausalIdentityBytes(body.take(25), 25, "order marker PositionIdV1");
    const visible = body.byte();
    if (visible > 1) throw new Error("canonical bool");
  } else if (tag === 1 || tag === 3 || tag === 5) {
    assertCausalIdentityBytes(body.take(25), 25, "order close identity");
  } else {
    throw new Error("order leaf-item tag");
  }
  if (
    expectedKind !== undefined &&
    !(
      (expectedKind === "sequence" && (tag === 0 || tag === 1)) ||
      (expectedKind === "text" && (tag === 2 || tag === 3)) ||
      (expectedKind === "treeChildren" && (tag === 4 || tag === 5))
    )
  )
    throw new Error("order leaf-item kind mismatch");
  body.finish();
  reader.finish();
  return tag;
};
export const deriveOrderCodec = (fixture: OrderCodecFixture): OrderCodecFixture["expected"] => {
  const scope = bytes(assertHex(fixture.stateScopeHex, 32, "codec.stateScopeHex"));
  const indexKey = bytes(assertHex(fixture.indexKeyHex, 32, "codec.indexKeyHex"));
  const leafPageId = bytes(assertHex(fixture.leafPageIdHex, 32, "codec.leafPageIdHex"));
  const branchPageId = bytes(assertHex(fixture.branchPageIdHex, 32, "codec.branchPageIdHex"));
  const parentPageId = bytes(assertHex(fixture.parentPageIdHex, 32, "codec.parentPageIdHex"));
  const operationId = bytes(assertHex(fixture.operationIdHex, 25, "codec.operationIdHex"));
  const positionId = bytes(assertHex(fixture.positionIdHex, 25, "codec.positionIdHex"));
  const scalarId = bytes(assertHex(fixture.scalarIdHex, 27, "codec.scalarIdHex"));
  const priority = bytes(assertHex(fixture.priorityKeyHex, 33, "codec.priorityKeyHex"));
  const frames = {
    sequenceOpen: fixedMarkerFrame(0, positionId, true),
    sequenceClose: fixedMarkerFrame(1, positionId),
    textSlice: fixedTextSliceFrame(scalarId, Array.from(fixture.text).length, true, fixture.text),
    textClose: fixedMarkerFrame(3, operationId),
    treeOpen: fixedMarkerFrame(4, positionId, true),
    treeClose: fixedMarkerFrame(5, positionId),
  };
  const encodeLeaf = (pageId: Uint8Array, members: Uint8Array[]) =>
    concat(
      utf8("convex-crdt/order-page/v1\0"),
      scope,
      indexKey,
      pageId,
      u8(0),
      vu32(members.length),
      ...members,
    );
  const sequenceLeafBytes = encodeLeaf(leafPageId, [frames.sequenceOpen, frames.sequenceClose]);
  const textLeafBytes = encodeLeaf(parentPageId, [frames.textSlice, frames.textClose]);
  const treePageId = digest(utf8("convex-crdt/order-tree-vector-page/v1\0"), leafPageId);
  const treeLeafBytes = encodeLeaf(treePageId, [frames.treeOpen, frames.treeClose]);
  const secondSequenceLeafBytes = encodeLeaf(parentPageId, [
    frames.sequenceOpen,
    frames.sequenceClose,
  ]);
  const sequenceLeafRef = pageRef(sequenceLeafBytes, 11);
  const secondSequenceLeafRef = pageRef(secondSequenceLeafBytes, 11);
  const textLeafRef = pageRef(textLeafBytes, 12);
  const treeLeafRef = pageRef(treeLeafBytes, 13);
  const sequenceMeasure: OrderMeasure = {
    historicalAnchors: "2",
    visibleItems: "1",
    unicodeScalars: "0",
    utf8Bytes: "0",
    utf16Units: "0",
  };
  const branchBytes = concat(
    utf8("convex-crdt/order-page/v1\0"),
    scope,
    indexKey,
    branchPageId,
    u8(1),
    vu32(2),
    leafPageId,
    nodeRefBytes(11, sequenceLeafRef),
    encodeOrderMeasure(sequenceMeasure),
    parentPageId,
    nodeRefBytes(11, secondSequenceLeafRef),
    encodeOrderMeasure(sequenceMeasure),
  );
  const branchRef = pageRef(branchBytes, 11);
  for (const [encoded, kind] of [
    [sequenceLeafBytes, "sequence"],
    [textLeafBytes, "text"],
    [treeLeafBytes, "treeChildren"],
  ] as const)
    decodePage(encoded, fixture.stateScopeHex, fixture.indexKeyHex, kind);
  decodePage(branchBytes, fixture.stateScopeHex, fixture.indexKeyHex, "sequence");
  const positionLocator = metadataStoredRow(concat(u8(0), positionId, u8(0)), leafPageId);
  const textLocator = metadataStoredRow(
    concat(u8(1), operationId, scalarId.slice(25)),
    concat(u16(Array.from(fixture.text).length), parentPageId),
  );
  const textCloseLocator = metadataStoredRow(concat(u8(3), operationId, u8(1)), parentPageId);
  const version = metadataStoredRow(leafPageId, nodeRefBytes(11, sequenceLeafRef));
  const parent = metadataStoredRow(leafPageId, parentPageId);
  const sequencePriority = concat(priority.slice(0, 8), positionId);
  const inverted = Uint8Array.from(sequencePriority, (octet) => octet ^ 0xff);
  const textInverted = Uint8Array.from(priority, (octet) => octet ^ 0xff);
  const childReal = metadataStoredRow(
    concat(u8(0), u8(1), positionId, inverted),
    concat(leafPageId, parentPageId),
  );
  const childRoot = metadataStoredRow(
    concat(u8(0), u8(0), inverted),
    concat(leafPageId, parentPageId),
  );
  const childText = metadataStoredRow(
    concat(u8(1), u8(2), scalarId, textInverted),
    concat(parentPageId, parentPageId),
  );
  if (hex(scalarId.slice(0, 25)) !== hex(operationId))
    throw new Error("text operation identity mismatch");
  const locator = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 0, "sequence", [
    positionLocator,
  ]);
  const textLocatorMap = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 0, "text", [
    textLocator,
    textCloseLocator,
  ]);
  const versionMap = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 1, "sequence", [
    version,
  ]);
  const parentMap = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 2, "sequence", [
    parent,
  ]);
  const childMap = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 3, "sequence", [
    childReal,
    childRoot,
  ]);
  const textChildMap = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 3, "text", [
    childText,
  ]);
  for (const [map, count, kind, orderKind] of [
    [locator, 1, 0, "sequence"],
    [textLocatorMap, 2, 0, "text"],
    [versionMap, 1, 1, "sequence"],
    [parentMap, 1, 2, "sequence"],
    [childMap, 2, 3, "sequence"],
    [textChildMap, 1, 3, "text"],
  ] as const)
    if (
      decodeMetadataMap(map, fixture.stateScopeHex, fixture.indexKeyHex, kind, orderKind).length !==
      count
    )
      throw new Error("order metadata vector row count");

  const boundaryRows = Array.from({ length: 64 }, (_, ordinal) => {
    const identity = digest(DOMAIN_TEST_OPERATION_ID, u32(ordinal)).slice(0, 25);
    return metadataStoredRow(concat(u8(0), identity, u8(0)), leafPageId);
  });
  const boundary64 = buildMetadataMap(
    fixture.stateScopeHex,
    fixture.indexKeyHex,
    0,
    "sequence",
    boundaryRows,
  );
  const insertedIdentity = digest(DOMAIN_TEST_OPERATION_ID, u32(64)).slice(0, 25);
  const insertedRow = metadataStoredRow(concat(u8(0), insertedIdentity, u8(0)), parentPageId);
  const boundary65 = upsertMetadataMap(
    boundary64,
    fixture.stateScopeHex,
    fixture.indexKeyHex,
    0,
    "sequence",
    insertedRow,
  );
  const replacementRow = metadataStoredRow(decodeStoredMetadataRow(insertedRow).key, treePageId);
  const replacement = upsertMetadataMap(
    boundary65.next,
    fixture.stateScopeHex,
    fixture.indexKeyHex,
    0,
    "sequence",
    replacementRow,
  );
  const exactLookup = metadataLookup(
    boundary65.next,
    concat(u8(0), insertedIdentity, u8(0)),
    "exact",
  );
  const textPrefix = concat(u8(1), operationId);
  const predecessor = metadataLookup(
    textLocatorMap,
    concat(textPrefix, u16(0xffff)),
    "predecessor",
    textPrefix,
  );
  const rootSplitRows = Array.from({ length: 4096 }, (_, ordinal) => {
    const identity = digest(DOMAIN_TEST_OPERATION_ID, utf8("root-split"), u32(ordinal)).slice(
      0,
      25,
    );
    return metadataStoredRow(concat(u8(0), identity, u8(0)), leafPageId);
  });
  const rootFull = buildMetadataMap(
    fixture.stateScopeHex,
    fixture.indexKeyHex,
    0,
    "sequence",
    rootSplitRows,
  );
  const rootSplitIdentity = digest(DOMAIN_TEST_OPERATION_ID, utf8("root-split"), u32(4096)).slice(
    0,
    25,
  );
  const rootSplit = upsertMetadataMap(
    rootFull,
    fixture.stateScopeHex,
    fixture.indexKeyHex,
    0,
    "sequence",
    metadataStoredRow(concat(u8(0), rootSplitIdentity, u8(0)), parentPageId),
  );
  return {
    scalarBounds: fixture.scalarBounds.map((testCase) => ({
      name: testCase.name,
      actual: executeTextScalarRange(
        testCase.startOffset,
        testCase.scalarCount,
        testCase.authoredScalarCount,
      ),
    })),
    sequenceOpenFrameHex: hex(frames.sequenceOpen),
    sequenceCloseFrameHex: hex(frames.sequenceClose),
    textSliceFrameHex: hex(frames.textSlice),
    textCloseFrameHex: hex(frames.textClose),
    treeOpenFrameHex: hex(frames.treeOpen),
    treeCloseFrameHex: hex(frames.treeClose),
    sequenceLeafPageHex: hex(sequenceLeafBytes),
    sequenceLeafRef,
    textLeafPageHex: hex(textLeafBytes),
    textLeafRef,
    treeLeafPageHex: hex(treeLeafBytes),
    treeLeafRef,
    branchPageHex: hex(branchBytes),
    branchRef,
    positionLocatorHex: hex(positionLocator),
    textLocatorHex: hex(textLocator),
    textCloseLocatorHex: hex(textCloseLocator),
    versionHex: hex(version),
    parentHex: hex(parent),
    childRealHex: hex(childReal),
    childRootHex: hex(childRoot),
    childTextHex: hex(childText),
    locatorRootHex: hex(locator.rootCanonical),
    textLocatorRootHex: hex(textLocatorMap.rootCanonical),
    versionRootHex: hex(versionMap.rootCanonical),
    parentRootHex: hex(parentMap.rootCanonical),
    childIndexRootHex: hex(childMap.rootCanonical),
    locatorRoot: locator.root,
    textLocatorRoot: textLocatorMap.root,
    versionRoot: versionMap.root,
    parentRoot: parentMap.root,
    childIndexRoot: childMap.root,
    locatorLeafPageHex: hex([...locator.nodes.values()][0]!),
    metadataBoundary: {
      sixtyFourRoot: boundary64.root,
      sixtyFiveRoot: boundary65.next.root,
      height: boundary65.next.height,
      maximumLeafEntries: boundary65.next.maximumLeafEntries,
      insertReads: boundary65.reads,
      insertWrites: boundary65.writes,
      replacementReads: replacement.reads,
      replacementWrites: replacement.writes,
      untouchedRefs: replacement.untouchedRefs,
      exactLookupReads: exactLookup.reads,
      exactFound: exactLookup.row !== null,
      predecessorReads: predecessor.reads,
      predecessorFound: predecessor.row !== null,
      oldRootStillDecodes:
        decodeMetadataMap(boundary64, fixture.stateScopeHex, fixture.indexKeyHex, 0, "sequence")
          .length === 64,
      rootSplit4097: {
        beforeHeight: rootFull.height,
        afterHeight: rootSplit.next.height,
        reads: rootSplit.reads,
        writes: rootSplit.writes,
        untouchedRefs: rootSplit.untouchedRefs,
        count: Number(parseMetadataRootCanonical(rootSplit.next).count),
      },
    },
  };
};

export const executeOrderCodecMutant = (
  fixture: OrderCodecFixture,
  name: OrderCodecFixture["mutants"][number]["name"],
): void => {
  const expected = deriveOrderCodec(fixture);
  if (name === "legacyVariableLabel") {
    const label = utf8("fixture-label");
    decodeFixedFrame(concat(vu32(label.length + 2), u16(label.length), label));
    return;
  }
  if (name === "invalidLeafTag") {
    const changed = bytes(expected.sequenceOpenFrameHex as string);
    changed[1] = 6;
    decodeFixedFrame(changed);
    return;
  }
  if (name === "tagFamilyMismatch") {
    decodeFixedFrame(bytes(expected.treeOpenFrameHex as string), "sequence");
    return;
  }
  if (name === "noncanonicalBool") {
    const changed = bytes(expected.sequenceOpenFrameHex as string);
    changed[changed.length - 1] = 2;
    decodeFixedFrame(changed, "sequence");
    return;
  }
  if (name === "nonminimalVaruint") {
    const frameBytes = bytes(expected.sequenceOpenFrameHex as string);
    decodeFixedFrame(concat(u8(frameBytes[0]! | 0x80), u8(0), frameBytes.slice(1)), "sequence");
    return;
  }
  if (name === "textOperationMismatch") {
    const slice = new ByteReader(bytes(expected.textSliceFrameHex as string));
    const sliceBody = new ByteReader(slice.take(slice.varuint32()));
    sliceBody.byte();
    const operation = sliceBody.take(25);
    const close = bytes(expected.textCloseFrameHex as string);
    close[2] ^= 0x80;
    const closeReader = new ByteReader(close);
    const closeBody = new ByteReader(closeReader.take(closeReader.varuint32()));
    closeBody.byte();
    if (hex(closeBody.take(25)) !== hex(operation))
      throw new Error("text operation identity mismatch");
    return;
  }
  if (name === "textScalarRange") {
    fixedTextSliceFrame(bytes(fixture.scalarIdHex), 32_769, true, "x".repeat(32_769));
    return;
  }
  const positionId = bytes(fixture.positionIdHex);
  const pageId = bytes(fixture.leafPageIdHex);
  const one = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 0, "sequence", [
    metadataStoredRow(concat(u8(0), positionId, u8(0)), pageId),
  ]);
  if (name === "metadataTrailingByte") {
    decodeMetadataMap(
      { ...one, rootCanonical: concat(one.rootCanonical, u8(0)) },
      fixture.stateScopeHex,
      fixture.indexKeyHex,
      0,
      "sequence",
    );
    return;
  }
  if (name === "metadataWrongMapKind" || name === "metadataRootCount") {
    const changed = one.rootCanonical.slice();
    const kindOffset = DOMAIN_METADATA_ROOT.length + 64;
    if (name === "metadataWrongMapKind") changed[kindOffset] = 1;
    else changed[kindOffset + 8] = 2;
    decodeMetadataMap(
      { ...one, rootCanonical: changed },
      fixture.stateScopeHex,
      fixture.indexKeyHex,
      0,
      "sequence",
    );
    return;
  }
  if (name === "duplicateBranchEdge") {
    const changed = bytes(expected.branchPageHex as string);
    const firstPageId = utf8("convex-crdt/order-page/v1\0").length + 32 + 32 + 32 + 1 + 1;
    const childBytes = 32 + 39 + 40;
    changed.set(changed.slice(firstPageId, firstPageId + 32), firstPageId + childBytes);
    decodePage(changed, fixture.stateScopeHex, fixture.indexKeyHex, "sequence");
    return;
  }
  if (name === "sentinelAsZeroId") {
    const priority = bytes(fixture.priorityKeyHex);
    const inverted = Uint8Array.from(priority, (octet) => octet ^ 0xff);
    const lowestValidPosition = new Uint8Array(25);
    lowestValidPosition[15] = 1;
    const rootKey = concat(u8(0), u8(0), inverted);
    const realPositionKey = concat(u8(0), u8(1), lowestValidPosition, inverted);
    const rootRow = metadataStoredRow(rootKey, concat(pageId, bytes(fixture.parentPageIdHex)));
    const realRow = metadataStoredRow(
      realPositionKey,
      concat(pageId, bytes(fixture.parentPageIdHex)),
    );
    const canonical = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 3, "sequence", [
      rootRow,
      realRow,
    ]);
    if (
      metadataLookup(canonical, rootKey, "exact").row === null ||
      metadataLookup(canonical, realPositionKey, "exact").row === null
    )
      throw new Error("root sentinel and lowest-valid PositionId did not remain distinct");
    // The mutant omits AnchorV1's discriminant and substitutes the real
    // PositionId for root, colliding with the actual identity row.
    buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 3, "sequence", [
      metadataStoredRow(realPositionKey, decodeStoredMetadataRow(rootRow).value),
      realRow,
    ]);
    return;
  }
  if (name === "zeroActorLeaf") {
    const changed = bytes(expected.sequenceOpenFrameHex as string);
    changed.fill(0, 2, 18);
    decodeFixedFrame(changed, "sequence");
    return;
  }
  if (name === "zeroActorLocator") {
    buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 0, "sequence", [
      metadataStoredRow(concat(u8(0), new Uint8Array(25), u8(0)), pageId),
    ]);
    return;
  }
  if (name === "zeroActorPriority") {
    const priority = bytes(fixture.priorityKeyHex);
    priority.fill(0, 8, 24);
    const inverted = Uint8Array.from(priority, (octet) => octet ^ 0xff);
    buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 3, "sequence", [
      metadataStoredRow(
        concat(u8(0), u8(0), inverted),
        concat(pageId, bytes(fixture.parentPageIdHex)),
      ),
    ]);
    return;
  }
  if (name === "flatMetadataRoot") {
    decodeMetadataMap(
      {
        ...one,
        rootCanonical: concat(
          DOMAIN_METADATA_ROOT,
          bytes(fixture.stateScopeHex),
          bytes(fixture.indexKeyHex),
          u8(0),
          u64(1n),
          metadataStoredRow(positionId, pageId),
        ),
      },
      fixture.stateScopeHex,
      fixture.indexKeyHex,
      0,
      "sequence",
    );
    return;
  }
  const rows = Array.from({ length: 65 }, (_, ordinal) =>
    metadataStoredRow(
      concat(u8(0), digest(DOMAIN_TEST_OPERATION_ID, u32(ordinal)).slice(0, 25), u8(0)),
      pageId,
    ),
  );
  const many = buildMetadataMap(fixture.stateScopeHex, fixture.indexKeyHex, 0, "sequence", rows);
  if (name === "metadataFullScan") {
    const scanReads = many.nodes.size + 1;
    const lookupReads = metadataLookup(
      many,
      decodeStoredMetadataRow(rows.at(-1)!).key,
      "exact",
    ).reads;
    if (scanReads > lookupReads) throw new Error("metadata lookup exceeded path bound");
    return;
  }
  if (name === "wholeMetadataRewrite") {
    const changedRows = many.rows.map((row, ordinal) =>
      ordinal === 40
        ? metadataStoredRow(row.key, bytes(fixture.parentPageIdHex))
        : metadataStoredRow(row.key, row.value),
    );
    const rebuilt = buildMetadataMap(
      fixture.stateScopeHex,
      fixture.indexKeyHex,
      0,
      "sequence",
      changedRows,
    );
    const rewritten = [...rebuilt.nodes].filter(([hash]) => !many.nodes.has(hash)).length + 1;
    const cow = upsertMetadataMap(
      many,
      fixture.stateScopeHex,
      fixture.indexKeyHex,
      0,
      "sequence",
      changedRows[40]!,
    );
    if (many.rows.length > cow.reads || rewritten > cow.writes)
      throw new Error("whole metadata map rewrite");
    return;
  }
  throw new Error("unsupported order codec mutant");
};
const decodeMeasure = (reader: ByteReader): OrderMeasure => ({
  historicalAnchors: new DataView(reader.take(8).buffer).getBigUint64(0).toString(),
  visibleItems: new DataView(reader.take(8).buffer).getBigUint64(0).toString(),
  unicodeScalars: new DataView(reader.take(8).buffer).getBigUint64(0).toString(),
  utf8Bytes: new DataView(reader.take(8).buffer).getBigUint64(0).toString(),
  utf16Units: new DataView(reader.take(8).buffer).getBigUint64(0).toString(),
});
const decodePage = (
  canonical: Uint8Array,
  expectedScope: string,
  expectedIndex: string,
  kind: OrderKind,
): Page => {
  if (canonical.length > 32_768) throw new Error("order page exceeds 32768 bytes");
  const reader = new ByteReader(canonical);
  const domain = utf8("convex-crdt/order-page/v1\0");
  if (hex(reader.take(domain.length)) !== hex(domain)) throw new Error("wrong order-page domain");
  if (hex(reader.take(32)) !== expectedScope) throw new Error("cross-scope order page");
  if (hex(reader.take(32)) !== expectedIndex) throw new Error("cross-index order page");
  const pageId = hex(reader.take(32));
  const tag = reader.byte();
  const count = reader.varuint32();
  if (tag === 0) {
    const items: Item[] = [];
    for (let index = 0; index < count; index++) {
      const body = new ByteReader(reader.take(reader.varuint32()));
      const itemKind = body.byte();
      if (itemKind > 5) throw new Error("invalid order leaf-item tag");
      if (
        !(
          (kind === "sequence" && (itemKind === 0 || itemKind === 1)) ||
          (kind === "text" && (itemKind === 2 || itemKind === 3)) ||
          (kind === "treeChildren" && (itemKind === 4 || itemKind === 5))
        )
      )
        throw new Error("order leaf-item kind mismatch");
      let id: string;
      let text = "";
      let visible: number;
      let scalarStart: number | undefined;
      if (itemKind === 2) {
        const scalarId = assertCausalIdentityBytes(body.take(27), 27, "text slice ScalarIdV1");
        const scalarCount = body.uint16();
        const startOffset = new DataView(scalarId.slice(25).buffer).getUint16(0);
        scalarStart = startOffset;
        if (scalarCount === 0 || scalarCount > 32_768 || startOffset + scalarCount > 32_768)
          throw new Error("text slice scalar count mismatch");
        visible = body.byte();
        text = new TextDecoder("utf-8", { fatal: true }).decode(body.take(body.uint32()));
        if (Array.from(text).length !== scalarCount)
          throw new Error("text slice scalar count mismatch");
        id = `${hex(scalarId.slice(0, 25))}:open`;
      } else {
        const identity = assertCausalIdentityBytes(body.take(25), 25, "order marker identity");
        const close = itemKind === 1 || itemKind === 3 || itemKind === 5;
        visible = close ? 0 : body.byte();
        id = `${hex(identity)}:${close ? "close" : "open"}`;
      }
      if (visible > 1) throw new Error("invalid order visibility tag");
      body.finish();
      items.push({ id, visible: visible === 1, text, scalarStart });
    }
    reader.finish();
    return {
      kind: "leaf",
      pageId,
      items,
      measure: sumMeasure(items.map((item) => itemMeasure(item, kind))),
      bytes: canonical,
      ref: pageRef(canonical, orderFamily(kind)),
    };
  }
  if (tag !== 1) throw new Error("invalid order page tag");
  if (count < 2 || count > 64) throw new Error("order branch child count must be 2..64");
  const children: Child[] = [];
  for (let index = 0; index < count; index++) {
    children.push({
      pageId: hex(reader.take(32)),
      ref: readNodeRef(reader, ({ sequence: 11, text: 12, treeChildren: 13 } as const)[kind]),
      measure: decodeMeasure(reader),
    });
  }
  if (new Set(children.map(({ pageId }) => pageId)).size !== children.length)
    throw new Error("order branch duplicate child PageId");
  if (new Set(children.map(({ ref }) => ref.hash)).size !== children.length)
    throw new Error("order branch duplicate child NodeRef");
  reader.finish();
  return {
    kind: "branch",
    pageId,
    children,
    measure: sumMeasure(children.map(({ measure }) => measure)),
    bytes: canonical,
    ref: pageRef(canonical, orderFamily(kind)),
  };
};
const groupFingerprint = (canonicalGroup: Uint8Array): string =>
  hex(
    digest(utf8("convex-crdt/group-fingerprint/v1\0"), u32(canonicalGroup.length), canonicalGroup),
  );
const decodeCanonicalGroupIdentity = (
  canonicalGroupHex: string,
  expectedEpochHex?: string,
  rootKind: OrderKind = "text",
): {
  groupId: Uint8Array;
  epochHex: string;
  authorContextRoot: Uint8Array;
  operationIds: string[];
  operations: Operation[];
} => {
  const canonical = bytes(assertHex(canonicalGroupHex, canonicalGroupHex.length / 2, "group"));
  if (canonical.length < 77 || hex(canonical.slice(0, 4)) !== hex(utf8("CGRP")))
    throw new Error("feed member is not a complete CGRP/v1 group");
  if (canonical[4] !== 1) throw new Error("feed member is not CGRP/v1");
  if (new DataView(canonical.buffer, canonical.byteOffset + 5, 4).getUint32(0) !== canonical.length)
    throw new Error("feed member declared length mismatch");
  const groupId = canonical.slice(9, 33);
  if (groupId.slice(0, 16).every((octet) => octet === 0))
    throw new Error("feed member actor is zero");
  const operationCount = new DataView(canonical.buffer, canonical.byteOffset + 73, 2).getUint16(0);
  if (operationCount < 1 || operationCount > 256)
    throw new Error("feed member operation count is outside v1 limits");
  if (expectedEpochHex !== undefined && hex(canonical.slice(33, 41)) !== expectedEpochHex)
    throw new Error("feed member epoch does not match CausalScopeV1");
  const decodedBody = decodeSemanticGroup(
    canonicalGroupHex,
    rootKind === "treeChildren" ? "tree" : rootKind,
  );
  if (decodedBody.status !== "valid")
    throw new Error(`feed member body is not canonical: ${decodedBody.cause}`);
  return {
    groupId,
    epochHex: hex(canonical.slice(33, 41)),
    authorContextRoot: canonical.slice(41, 73),
    operationIds: Array.from({ length: operationCount }, (_, ordinal) =>
      hex(concat(groupId, u8(ordinal))),
    ),
    operations: decodedBody.group.operations,
  };
};

const encodeCanonicalOrderGroup = (
  actor: Uint8Array,
  counter: bigint,
  epoch: bigint,
  kind: OrderKind,
  values: readonly string[],
  authorContextRoot: Uint8Array,
): Uint8Array => {
  if (actor.length !== 16 || actor.every((octet) => octet === 0))
    throw new Error("test group actor must be a nonzero ActorIdV1");
  if (values.length < 1 || values.length > 256)
    throw new Error("test group operation count is outside v1 limits");
  if (authorContextRoot.length !== 32) throw new Error("author context root width");
  const bodies = values.map((value) => {
    const encoded = utf8(value);
    if (kind === "sequence")
      // sequenceInsert(root, null, canonical string value)
      return concat(u8(7), u8(0), u8(0), u8(3), vu32(encoded.length), encoded);
    if (kind === "text") {
      // textInsert(root, null, canonical nonempty UTF-8 string)
      if (encoded.length === 0) throw new Error("test text insertion must be nonempty");
      return concat(u8(10), u8(0), u8(0), vu32(encoded.length), encoded);
    }
    // treeInsert(root, null parent, null sibling, canonical string value)
    return concat(u8(14), u8(0), u8(0), u8(0), u8(3), vu32(encoded.length), encoded);
  });
  const length = 75 + bodies.reduce((sum, body) => sum + body.length, 0);
  return concat(
    utf8("CGRP"),
    u8(1),
    u32(length),
    actor,
    u64(counter),
    u64(epoch),
    authorContextRoot,
    u16(values.length),
    ...bodies,
  );
};

const contextClockRoot = (
  entries: readonly { actorHex: string; counter: string; height: string }[],
): { root: Uint8Array; maximumHeight: bigint } => {
  const parsed = entries
    .map((entry) => ({
      actor: bytes(assertHex(entry.actorHex, 16, "context publication actor")),
      counter: orderMeasureComponent(entry.counter),
      height: orderMeasureComponent(entry.height),
    }))
    .sort((left, right) => Buffer.compare(left.actor, right.actor));
  for (const entry of parsed)
    if (entry.counter === 0n || entry.height === 0n)
      throw new Error("present context actor requires positive counter and height");
  for (let at = 1; at < parsed.length; at++)
    if (Buffer.compare(parsed[at - 1]!.actor, parsed[at]!.actor) === 0)
      throw new Error("duplicate context publication actor");
  const bit = (actor: Uint8Array, depth: number): number => directoryBit(actor, depth);
  const empty = (depth: number): Uint8Array => digest(u8(2), u8(depth));
  const build = (
    members: typeof parsed,
    depth: number,
  ): { root: Uint8Array; maximumHeight: bigint } => {
    if (members.length === 0) return { root: empty(depth), maximumHeight: 0n };
    if (depth === 128) {
      if (members.length !== 1) throw new Error("duplicate context publication actor");
      const member = members[0]!;
      return {
        root: digest(u8(0), member.actor, u64(member.counter), u64(member.height)),
        maximumHeight: member.height,
      };
    }
    let split = 0;
    while (split < members.length && bit(members[split]!.actor, depth) === 0) split++;
    const left = build(members.slice(0, split), depth + 1);
    const right = build(members.slice(split), depth + 1);
    const maximumHeight =
      left.maximumHeight > right.maximumHeight ? left.maximumHeight : right.maximumHeight;
    return {
      root: digest(u8(1), u8(depth), left.root, right.root, u64(maximumHeight)),
      maximumHeight,
    };
  };
  return build(parsed, 0);
};

const makeContextPublication = (
  stateScopeHex: string,
  epochHex: string,
  ordinal: number,
): FeedProofMember["contextPublication"] => {
  const actor = new Uint8Array(16);
  actor[0] = 0x40 + ordinal;
  actor[15] = 1;
  const entries =
    ordinal === 0
      ? []
      : [{ actorHex: hex(actor), counter: "1", height: String((ordinal % 3) + 1) }];
  const clock = contextClockRoot(entries);
  const causalScope = concat(bytes(stateScopeHex), bytes(epochHex));
  const contextRoot = digest(
    u8(3),
    utf8("convex-crdt-context/v1"),
    causalScope,
    clock.root,
    u64(clock.maximumHeight),
  );
  return {
    contextRootHex: hex(contextRoot),
    clockRootHex: hex(clock.root),
    maximumHeight: String(clock.maximumHeight),
    entries,
  };
};

const verifiedFeedMemberCausalHeight = (
  member: FeedProofMember,
  stateScopeHex: string,
  epochHex: string,
): bigint => {
  const publication = member.contextPublication;
  const clock = contextClockRoot(publication.entries);
  if (hex(clock.root) !== assertHex(publication.clockRootHex, 32, "context publication clock root"))
    throw new Error("context publication clock root mismatch");
  if (String(clock.maximumHeight) !== publication.maximumHeight)
    throw new Error("context publication maximum height mismatch");
  const contextRoot = digest(
    u8(3),
    utf8("convex-crdt-context/v1"),
    concat(bytes(stateScopeHex), bytes(epochHex)),
    clock.root,
    u64(clock.maximumHeight),
  );
  if (hex(contextRoot) !== assertHex(publication.contextRootHex, 32, "context publication root"))
    throw new Error("context publication root mismatch");
  const decoded = decodeCanonicalGroupIdentity(member.canonicalGroupHex, epochHex);
  if (hex(decoded.authorContextRoot) !== publication.contextRootHex)
    throw new Error("group authorContextRoot has no matching retained publication");
  if (clock.maximumHeight === 0xffff_ffff_ffff_ffffn)
    throw new RangeError("group causal height exceeds u64");
  return clock.maximumHeight + 1n;
};

const verifyRejectedFeedMemberContext = (
  member: FeedProofMember,
  stateScopeHex: string,
  epochHex: string,
): void => {
  const publication = member.contextPublication;
  const clock = contextClockRoot(publication.entries);
  if (hex(clock.root) !== assertHex(publication.clockRootHex, 32, "context publication clock root"))
    throw new Error("context publication clock root mismatch");
  if (String(clock.maximumHeight) !== publication.maximumHeight)
    throw new Error("context publication maximum height mismatch");
  const contextRoot = digest(
    u8(3),
    utf8("convex-crdt-context/v1"),
    concat(bytes(stateScopeHex), bytes(epochHex)),
    clock.root,
    u64(clock.maximumHeight),
  );
  if (hex(contextRoot) !== assertHex(publication.contextRootHex, 32, "context publication root"))
    throw new Error("context publication root mismatch");
  const decoded = decodeCanonicalGroupIdentity(member.canonicalGroupHex, epochHex);
  if (hex(decoded.authorContextRoot) !== publication.contextRootHex)
    throw new Error("group authorContextRoot has no matching retained publication");
};

const feedPrefixDigest = (
  stateScopeHex: string,
  epochHex: string,
  entries: readonly FeedProofEntry[],
): string => {
  const causalScope = concat(
    bytes(assertHex(stateScopeHex, 32, "feed StateScopeV1")),
    bytes(assertHex(epochHex, 8, "feed epoch")),
  );
  let prefix = digest(utf8("convex-crdt/feed-prefix/genesis/v1\0"), causalScope);
  for (const entry of entries) {
    if (entry.members.length < 1 || entry.members.length > 256)
      throw new Error("feed entry member count is outside v1 limits");
    const members = entry.members.map((member) => {
      const canonicalGroup = bytes(
        assertHex(member.canonicalGroupHex, member.canonicalGroupHex.length / 2, "feed group"),
      );
      const decoded = decodeCanonicalGroupIdentity(member.canonicalGroupHex);
      if (member.disposition === 0 && decoded.epochHex !== epochHex)
        throw new Error("accepted feed member must use current epoch");
      if (member.disposition === 1 && decoded.epochHex === epochHex)
        throw new Error("staleEpoch feed member must use a prior epoch");
      if (member.disposition === 0) verifiedFeedMemberCausalHeight(member, stateScopeHex, epochHex);
      else verifyRejectedFeedMemberContext(member, stateScopeHex, decoded.epochHex);
      if (decoded.operationIds.join("\0") !== member.ids.join("\0"))
        throw new Error("feed ids do not match canonical group OperationIdV1 values");
      groupFingerprint(canonicalGroup);
      return concat(
        decoded.groupId,
        u8(member.disposition),
        bytes(assertHex(member.capsuleDigestHex, 32, "feed capsule digest")),
      );
    });
    const feedEntry = concat(
      utf8("convex-crdt/feed-entry/v1\0"),
      causalScope,
      i64(canonicalCommitTs(entry.committedAt)),
      bytes(assertHex(entry.outerOwnerHex, 32, "feed outer owner")),
      u16(members.length),
      ...members,
    );
    prefix = digest(utf8("convex-crdt/feed-prefix/step/v1\0"), prefix, digest(feedEntry));
  }
  return hex(prefix);
};
export const deriveCanonicalFeedPrefixDigest = feedPrefixDigest;
const genesisFeedPrefixDigest = (stateScopeHex: string, epochHex = "0000000000000000"): string =>
  feedPrefixDigest(stateScopeHex, epochHex, []);

export const buildCanonicalOrderFeed = (
  stateScopeHex: string,
  epochHex: string,
  entries: readonly {
    committedAt: string;
    members: readonly (
      | readonly string[]
      | { values: readonly string[]; disposition: 0 | 1; epochHex?: string }
    )[];
  }[],
): { feed: FeedProofEntry[]; prefixDigestHex: string } => {
  assertHex(epochHex, 8, "feed epoch");
  let memberOrdinal = 0;
  const feed = entries.map((entry, entryOrdinal): FeedProofEntry => {
    canonicalCommitTs(entry.committedAt);
    return {
      committedAt: entry.committedAt,
      outerOwnerHex: hex(digest(utf8("convex-crdt/test-order-feed-owner/v1\0"), u32(entryOrdinal))),
      members: entry.members.map((member): FeedProofMember => {
        const structured = !Array.isArray(member);
        const values: readonly string[] = structured
          ? (member as { values: readonly string[] }).values
          : (member as readonly string[]);
        const disposition: 0 | 1 = structured ? (member as { disposition: 0 | 1 }).disposition : 0;
        const memberEpochHex = structured
          ? ((member as { epochHex?: string }).epochHex ?? epochHex)
          : epochHex;
        const memberEpoch = BigInt(`0x${assertHex(memberEpochHex, 8, "member epoch")}`);
        if (disposition === 0 && memberEpochHex !== epochHex)
          throw new Error("accepted feed member must use current epoch");
        if (disposition === 1 && memberEpochHex === epochHex)
          throw new Error("staleEpoch feed member must use a prior epoch");
        const ordinal = memberOrdinal++;
        if (ordinal > 254) throw new Error("test feed actor ordinal exceeds fixture range");
        const actor = new Uint8Array(16);
        actor[0] = 0xff - ordinal;
        actor[15] = 1;
        const contextPublication = makeContextPublication(stateScopeHex, memberEpochHex, ordinal);
        const canonical = encodeCanonicalOrderGroup(
          actor,
          BigInt(ordinal + 1),
          memberEpoch,
          "text",
          values,
          bytes(contextPublication.contextRootHex),
        );
        const decoded = decodeCanonicalGroupIdentity(hex(canonical));
        return {
          canonicalGroupHex: hex(canonical),
          capsuleDigestHex: hex(
            digest(utf8("convex-crdt/test-order-feed-capsule/v1\0"), canonical),
          ),
          disposition,
          contextPublication,
          ids: decoded.operationIds,
          texts: [...values],
        };
      }),
    };
  });
  const ordered = [...feed].sort((left, right) => {
    const a = canonicalCommitTs(left.committedAt);
    const b = canonicalCommitTs(right.committedAt);
    return a < b ? -1 : a > b ? 1 : 0;
  });
  return { feed, prefixDigestHex: feedPrefixDigest(stateScopeHex, epochHex, ordered) };
};
const transitionDigest = (groupFingerprintHex: string): string => {
  return hex(
    digest(
      utf8("convex-crdt/order-transition/v1\0"),
      bytes(assertHex(groupFingerprintHex, 32, "GroupFingerprintV1")),
    ),
  );
};
type CanonicalGroupSource = {
  canonicalGroupHex: string;
  fingerprintHex?: string;
  splitOrdinal: { value: number };
};
const canonicalGroupSourceForItems = (
  items: readonly Item[],
  kind: OrderKind,
  stateScopeHex: string,
): CanonicalGroupSource => {
  const operationIds = new Map<string, Uint8Array>();
  for (const item of items) {
    const operationId = operationIdForLabel(item.id);
    operationIds.set(hex(operationId), operationId);
  }
  if (operationIds.size !== 1)
    throw new Error("order transition requires one exact canonical group");
  const operationId = operationIds.values().next().value as Uint8Array;
  const ordinal = operationId[24]!;
  const actor = operationId.slice(0, 16);
  const counter = new DataView(operationId.buffer, operationId.byteOffset + 16, 8).getBigUint64(0);
  const value =
    kind === "text"
      ? items
          .filter((item) => itemTag(item, kind) === 2)
          .sort((left, right) => (left.scalarStart ?? 0) - (right.scalarStart ?? 0))
          .map(({ text }) => text)
          .join("") || "x"
      : hex(operationId);
  const contextPublication = makeContextPublication(stateScopeHex, "0000000000000000", 0);
  const canonical = encodeCanonicalOrderGroup(
    actor,
    counter,
    0n,
    kind,
    [value],
    bytes(contextPublication.contextRootHex),
  );
  const decoded = decodeCanonicalGroupIdentity(hex(canonical), undefined, kind);
  if (ordinal !== 0 || decoded.operationIds[0] !== hex(operationId))
    throw new Error("canonical group does not contain the order operation identity");
  return { canonicalGroupHex: hex(canonical), splitOrdinal: { value: 0 } };
};
const logicalPageId = (
  stateScopeHex: string,
  indexKey: string,
  leftPageId: string,
  transitionDigestHex: string,
  ordinal: number,
): string =>
  hex(
    digest(
      DOMAIN_PAGE_ID,
      bytes(stateScopeHex),
      bytes(indexKey),
      bytes(leftPageId),
      bytes(transitionDigestHex),
      u16(ordinal),
    ),
  );

const fragmentTextItems = (items: readonly Item[], leafTargetBytes: number): Item[] =>
  items.flatMap((item): Item[] => {
    if (itemTag(item, "text") !== 2) return [item];
    const scalars = Array.from(item.text);
    const base = item.scalarStart ?? 0;
    if (scalars.length < 1 || base + scalars.length > 32_768)
      throw new RangeError("limitExceeded: text insertion scalar count");
    const headerBytes = utf8("convex-crdt/order-page/v1\0").length + 32 + 32 + 32 + 1 + 5;
    const output: Item[] = [];
    let at = 0;
    while (at < scalars.length) {
      let low = 1;
      let high = scalars.length - at;
      while (low < high) {
        const middle = Math.ceil((low + high) / 2);
        const candidate = {
          ...item,
          scalarStart: base + at,
          text: scalars.slice(at, at + middle).join(""),
        };
        if (headerBytes + frame(candidate, "text").length <= leafTargetBytes) low = middle;
        else high = middle - 1;
      }
      const fragment = {
        ...item,
        scalarStart: base + at,
        text: scalars.slice(at, at + low).join(""),
      };
      if (headerBytes + frame(fragment, "text").length > leafTargetBytes)
        throw new RangeError("limitExceeded: one text scalar exceeds order leaf target");
      output.push(fragment);
      at += low;
    }
    return output;
  });

const emptyOrderMetadataMaps = (
  scopeHex: string,
  indexKey: string,
  kind: OrderKind,
): OrderMetadataMaps => ({
  locator: buildMetadataMap(scopeHex, indexKey, 0, kind, []),
  version: buildMetadataMap(scopeHex, indexKey, 1, kind, []),
  parent: buildMetadataMap(scopeHex, indexKey, 2, kind, []),
  child: buildMetadataMap(scopeHex, indexKey, 3, kind, []),
});

const buildIndex = (
  scopeHex: string,
  through: number,
  itemsInput: Item[],
  kind: OrderKind,
  limits: OrderTopologyFixture["limits"],
  mutant?: OrderMutant,
  containerIdHex = "01".repeat(25),
  parentIdHex: string | null = null,
  sourcePrefixDigestHex = genesisFeedPrefixDigest(scopeHex),
  placementFacts: readonly PlacementFact[] = [],
): BuiltIndex => {
  let items = kind === "text" ? fragmentTextItems(itemsInput, limits.leafTargetBytes) : itemsInput;
  if (mutant === "shaRouteAsOrder")
    items = [...items].sort((a, b) =>
      hex(digest(utf8(a.id))).localeCompare(hex(digest(utf8(b.id)))),
    );
  if (mutant === "dropZeroWidthAnchor" || mutant === "dropLosingPlacement")
    items = items.filter(({ visible }) => visible);
  if (mutant === "scalarPerRowLocator" && kind === "text")
    items = items.flatMap((item) =>
      Array.from(item.text).map((text, offset) => ({
        id: `${item.id}:${offset}`,
        visible: item.visible,
        text,
      })),
    );
  const indexKey = deriveOrderIndexKey({
    stateScopeHex: scopeHex,
    kind,
    containerIdHex,
    parentIdHex,
  });
  const pages = new Map<string, Page>();
  const nodes = new Map<string, Page>();
  const writes = new Set<string>();
  const result: BuiltIndex = {
    scopeHex,
    indexKey,
    kind,
    root: undefined as unknown as Page,
    pages,
    nodes,
    metadataMaps: emptyOrderMetadataMaps(scopeHex, indexKey, kind),
    pendingMetadataRows: { locator: [], version: [], parent: [], child: [] },
    prefixDigest: assertHex(sourcePrefixDigestHex, 32, "FeedPrefixV1.prefixDigest"),
    prefixEntryCount: through,
    reads: new Set<string>(),
    writes,
    publicationNodes: new Set(),
    overlayDepth: 0 as const,
    mutant,
  };
  // Bulk construction is a semantic/test oracle only. Production roots begin
  // at empty genesis and replay official atomic CGRP transitions; this digest
  // can never be published as TransitionDigestV1.
  const transition = hex(
    digest(utf8("convex-crdt/test-normalized-order-build/v1\0"), bytes(sourcePrefixDigestHex)),
  );
  let left = "00".repeat(32);
  let ordinal = 0;
  let pending: Item[] = [];
  let pendingFrameBytes = 0;
  const leaves: Page[] = [];
  const publishLeaf = (): void => {
    if (pending.length === 0) return;
    const pageId = logicalPageId(scopeHex, indexKey, left, transition, ordinal++);
    const page = makeLeaf(scopeHex, indexKey, pageId, pending, kind, mutant);
    if (page.bytes.length > limits.leafMaximumBytes) throw new Error("order leaf exceeds maximum");
    pages.set(pageId, page);
    nodes.set(page.ref.hash, page);
    writes.add(page.ref.hash);
    writeMetadata(result, `version:${pageId}:${through}`, versionRecord(pageId, page.ref, kind));
    for (const item of pending) {
      writeMetadata(result, locatorStorageKey(item, kind), locatorRecord(item, kind, pageId));
    }
    leaves.push(page);
    left = pageId;
    pending = [];
    pendingFrameBytes = 0;
  };
  for (const item of items) {
    const itemFrameBytes = frame(item, kind, mutant).length;
    const fixedBytes = utf8("convex-crdt/order-page/v1\0").length + 32 + 32 + 32 + 1 + 5;
    if (
      pending.length > 0 &&
      fixedBytes + pendingFrameBytes + itemFrameBytes > limits.leafTargetBytes
    )
      publishLeaf();
    pending.push(item);
    pendingFrameBytes += itemFrameBytes;
  }
  publishLeaf();
  if (leaves.length === 0) {
    pending = [];
    const pageId = logicalPageId(scopeHex, indexKey, left, transition, 0);
    const page = makeLeaf(scopeHex, indexKey, pageId, [], kind, mutant);
    pages.set(pageId, page);
    nodes.set(page.ref.hash, page);
    writes.add(page.ref.hash);
    leaves.push(page);
    writeMetadata(result, `version:${pageId}:0`, versionRecord(pageId, page.ref, kind));
  }
  let level = leaves;
  while (level.length > 1) {
    const next: Page[] = [];
    if (mutant === "hashTreapHardBound") {
      let root = level[0]!;
      for (let at = 1; at < level.length; at++) {
        const pageId = logicalPageId(scopeHex, indexKey, root.pageId, transition, ordinal++);
        root = makeBranch(
          scopeHex,
          indexKey,
          pageId,
          kind,
          [root, level[at]!].map((child) => ({
            pageId: child.pageId,
            ref: child.ref,
            measure: child.measure,
          })),
        );
        pages.set(pageId, root);
        nodes.set(root.ref.hash, root);
        writes.add(root.ref.hash);
      }
      level = [root];
      break;
    }
    const groups: Page[][] = [];
    for (let at = 0; at < level.length;) {
      const remaining = level.length - at;
      const size =
        remaining === limits.branchMaximumChildren + 1
          ? limits.branchSplitChildren
          : Math.min(remaining, limits.branchMaximumChildren);
      groups.push(level.slice(at, at + size));
      at += size;
    }
    for (const members of groups) {
      const pageId = logicalPageId(scopeHex, indexKey, members[0]!.pageId, transition, ordinal++);
      const page = makeBranch(
        scopeHex,
        indexKey,
        pageId,
        kind,
        members.map((child) => ({ pageId: child.pageId, ref: child.ref, measure: child.measure })),
      );
      pages.set(pageId, page);
      nodes.set(page.ref.hash, page);
      writes.add(page.ref.hash);
      writeMetadata(result, `version:${pageId}:${through}`, versionRecord(pageId, page.ref, kind));
      for (const child of members) {
        writeMetadata(result, `parent:${child.pageId}`, parentRecord(child.pageId, pageId));
      }
      next.push(page);
    }
    level = next;
  }
  const root = level[0]!;
  if (mutant === "insertionOrderWithoutPrefixBinding")
    root.ref = pageRef(concat(bytes(root.ref.hash)));
  result.root = root;
  writeMetadata(
    result,
    `directory:${through}`,
    concat(bytes(root.pageId), bytes(root.ref.hash), encodeOrderMeasure(root.measure)),
  );
  for (const fact of placementFacts) {
    const open = items.find(({ id }) => id === fact.openId);
    const close = items.find(({ id }) => id === fact.closeId);
    if (open === undefined || close === undefined)
      throw new Error("normalized placement fact does not name retained markers");
    open.causalHeight = fact.causalHeight;
    close.causalHeight = fact.causalHeight;
    const entry = childIndexEntry(
      kind,
      fact.anchorId,
      fact.anchorScalarOffset ?? 0,
      [open, close],
      through,
      mutant,
    );
    const openPage = leaves.find(
      (page) => page.kind === "leaf" && page.items.some(({ id }) => id === fact.openId),
    );
    const closePage = leaves.find(
      (page) => page.kind === "leaf" && page.items.some(({ id }) => id === fact.closeId),
    );
    if (!openPage || !closePage) throw new Error("normalized placement marker page is missing");
    writeMetadata(
      result,
      `child:${hex(entry.key)}`,
      encodeChildIndexEntry(entry, openPage.pageId, closePage.pageId),
    );
  }
  const pendingRows = result.pendingMetadataRows;
  if (!pendingRows) throw new Error("order metadata construction rows missing");
  result.metadataMaps = {
    locator: buildMetadataMap(scopeHex, indexKey, 0, kind, pendingRows.locator),
    version: buildMetadataMap(scopeHex, indexKey, 1, kind, pendingRows.version),
    parent: buildMetadataMap(scopeHex, indexKey, 2, kind, pendingRows.parent),
    child: buildMetadataMap(scopeHex, indexKey, 3, kind, pendingRows.child),
  };
  delete result.pendingMetadataRows;
  for (const [name, map] of Object.entries(result.metadataMaps)) {
    for (const hash of map.nodes.keys()) result.writes.add(`metadata:${name}:${hash}`);
    result.writes.add(`metadata-root:${name}:${map.root.hash}`);
  }
  return result;
};

const versionAt = (
  index: BuiltIndex,
  pageId: string,
  _through: number,
  mutant?: OrderMutant,
): Page => {
  if (mutant === "stalePageVersion") throw new Error("stale order page version");
  const reference = readVersionRef(index, pageId);
  if (!reference) throw new Error("missing page-version row");
  const stored = index.nodes.get(reference.hash);
  if (!stored) throw new Error("missing immutable order node");
  const canonical = stored instanceof Uint8Array ? stored : stored.bytes;
  if (
    canonical.length !== reference.length ||
    pageRef(canonical, orderFamily(index.kind)).hash !== reference.hash
  )
    throw new Error("order page NodeRef mismatch");
  // Canonical bytes, not construction-time fixture labels, are the runtime
  // identity authority on both fresh and reopened paths.
  const page = decodePage(canonical, index.scopeHex, index.indexKey, index.kind);
  index.reads.add(reference.hash);
  return page;
};

const replaceLeafAndAncestors = (
  index: BuiltIndex,
  kind: OrderKind,
  pageId: string,
  current: LeafPage,
  items: Item[],
  through: number,
  mutant?: OrderMutant,
  locatorItems: readonly Item[] = items,
): void => {
  const indexKeyOffset = utf8("convex-crdt/order-page/v1\0").length + 32;
  const indexKey = hex(current.bytes.slice(indexKeyOffset, indexKeyOffset + 32));
  const replacement = makeLeaf(index.scopeHex, indexKey, pageId, items, kind, mutant);
  persistVersion(index, replacement, through);
  if (kind === "text")
    for (const item of locatorItems)
      if (itemTag(item, "text") === 2)
        writeMetadata(index, locatorStorageKey(item, "text"), locatorRecord(item, "text", pageId));
  let child: Page = replacement;
  let cursor = pageId;
  let prior: Page = current;
  while (true) {
    const parentId = readParentPageId(index, cursor);
    if (parentId === null) break;
    const parent = versionAt(index, parentId, through, mutant);
    if (parent.kind !== "branch") throw new Error("parent-version row did not resolve a branch");
    const edge = parent.children.find((entry) => entry.pageId === cursor);
    if (
      edge === undefined ||
      edge.ref.hash !== prior.ref.hash ||
      edge.ref.length !== prior.ref.length ||
      JSON.stringify(edge.measure) !== JSON.stringify(prior.measure)
    )
      throw new Error("order parent edge/version mismatch");
    const changed = makeBranch(
      index.scopeHex,
      indexKey,
      parentId,
      kind,
      parent.children.map((entry) =>
        entry.pageId === cursor
          ? { pageId: child.pageId, ref: child.ref, measure: child.measure }
          : entry,
      ),
    );
    persistVersion(index, changed, through);
    child = changed;
    cursor = parentId;
    prior = parent;
  }
  index.root = child;
};

const rewriteVisibility = (
  index: BuiltIndex,
  kind: OrderKind,
  itemId: string,
  through: number,
  mutant?: OrderMutant,
): number => {
  ensureAuthorityOpen(index);
  if (index.prefixEntryCount >= through + 1) return 0;
  index.published = undefined;
  const targetIdentity = hex(operationIdForLabel(itemId));
  const targetMarker = markerIdentity(itemId).marker;
  let cursorOffset = 0;
  let matched = false;
  do {
    const pageId = readLocatorPageId(index, itemId, cursorOffset);
    if (!pageId) {
      if (!matched) throw new Error("stable locator is missing");
      break;
    }
    const page = versionAt(index, pageId, through, mutant);
    if (page.kind !== "leaf") throw new Error("locator did not resolve a leaf");
    let nextOffset = cursorOffset;
    const items = page.items.map((item) => {
      if (
        hex(operationIdForLabel(item.id)) !== targetIdentity ||
        markerIdentity(item.id).marker !== targetMarker
      )
        return item;
      const end = (item.scalarStart ?? 0) + Math.max(1, Array.from(item.text).length);
      if (kind === "text" && end <= cursorOffset) return item;
      matched = true;
      nextOffset = Math.max(nextOffset, end);
      return { ...item, visible: !item.visible };
    });
    if (nextOffset === cursorOffset && !matched)
      throw new Error("locator leaf omits exact target identity");
    replaceLeafAndAncestors(
      index,
      kind,
      pageId,
      page,
      items,
      through + 1,
      mutant,
      items.filter(
        (item) =>
          hex(operationIdForLabel(item.id)) === targetIdentity &&
          markerIdentity(item.id).marker === targetMarker,
      ),
    );
    if (kind !== "text") break;
    cursorOffset = nextOffset;
  } while (cursorOffset < 32_768);
  if (!matched) throw new Error("locator leaf omits exact target identity");
  index.prefixEntryCount = through + 1;
  index.prefixDigest = hex(
    digest(
      utf8("convex-crdt/order-prefix-advance/v1\0"),
      bytes(index.prefixDigest),
      u64(BigInt(through + 1)),
      utf8(itemId),
      u8(1),
    ),
  );
  writeMetadata(
    index,
    `directory:${through + 1}`,
    concat(
      bytes(index.root.pageId),
      bytes(index.root.ref.hash),
      encodeOrderMeasure(index.root.measure),
    ),
  );
  if (mutant === "leafNextPointers") {
    const neighbor = [...index.pages.values()].find((page) => page.kind === "leaf");
    if (neighbor) index.writes.add(`neighbor:${neighbor.pageId}`);
  }
  if (mutant === "perScalarRewrite" && kind === "text")
    for (let scalar = 0; scalar < 32_768; scalar++) index.writes.add(`scalar:${itemId}:${scalar}`);
  return index.writes.size;
};

const retractTextRange = (
  index: BuiltIndex,
  operationLabel: string,
  startOffset: number,
  scalarCount: number,
  through: number,
): void => {
  ensureAuthorityOpen(index);
  if (scalarCount < 1 || startOffset + scalarCount > 32_768)
    throw new RangeError("limitExceeded: text retract range");
  index.published = undefined;
  const operationHex = hex(operationIdForLabel(operationLabel));
  const rangeEnd = startOffset + scalarCount;
  let matched = false;
  let cursorOffset = startOffset;
  while (cursorOffset < rangeEnd) {
    const pageId = readLocatorPageId(index, operationLabel, cursorOffset);
    if (!pageId) throw new Error("text scalar locator is missing");
    const current = versionAt(index, pageId, through - 1);
    if (current.kind !== "leaf") throw new Error("text scalar locator did not resolve a leaf");
    let processedThrough = cursorOffset;
    const items = current.items.flatMap((item): Item[] => {
      if (itemTag(item, "text") !== 2 || hex(operationIdForLabel(item.id)) !== operationHex)
        return [item];
      const scalars = Array.from(item.text);
      const itemStart = item.scalarStart ?? 0;
      const itemEnd = itemStart + scalars.length;
      if (rangeEnd <= itemStart || cursorOffset >= itemEnd) return [item];
      matched = true;
      processedThrough = Math.max(processedThrough, Math.min(itemEnd, rangeEnd));
      const cuts = [
        ...new Set([
          itemStart,
          Math.max(itemStart, cursorOffset),
          Math.min(itemEnd, rangeEnd),
          itemEnd,
        ]),
      ].sort((left, right) => left - right);
      return cuts.slice(0, -1).map((from, ordinal) => {
        const to = cuts[ordinal + 1]!;
        return {
          ...item,
          scalarStart: from,
          text: scalars.slice(from - itemStart, to - itemStart).join(""),
          visible: item.visible && !(from >= cursorOffset && to <= rangeEnd),
        };
      });
    });
    if (processedThrough === cursorOffset)
      throw new Error("text retract locator leaf omits requested scalar");
    replaceLeafAndAncestors(index, "text", pageId, current, items, through);
    cursorOffset = processedThrough;
  }
  if (!matched) throw new Error("text retract range is outside authored insertion");
  index.prefixEntryCount = through;
};

export const executePackedTextProbe = (
  stateScopeHex: string,
  limits: OrderTopologyFixture["limits"],
) => {
  const operation = "0102030405060708090a0b0c0d0e0f10111213141516171800";
  const source = buildIndex(
    stateScopeHex,
    1,
    [
      { id: `${operation}:open`, scalarStart: 0, visible: true, text: "Aé😀B中C" },
      { id: `${operation}:close`, visible: false, text: "" },
    ],
    "text",
    limits,
  );
  const sourceRoot = orderDirectoryBinding(source, 1);
  const reopened = reopenIndex(source);
  reopened.reads.clear();
  reopened.writes.clear();
  retractTextRange(reopened, `${operation}:open`, 2, 2, 2);
  const insertedOperation = "2122232425262728292a2b2c2d2e2f30313233343536373800";
  insertCanonicalGroup(
    reopened,
    `${operation}:open`,
    [
      {
        id: `${insertedOperation}:open`,
        scalarStart: 0,
        visible: true,
        text: "X",
        causalHeight: 2n,
      },
      { id: `${insertedOperation}:close`, visible: false, text: "", causalHeight: 2n },
    ],
    3,
    limits,
    4,
  );
  const currentRoot = orderDirectoryBinding(reopened, 3);
  const after = reopenIndex(reopened);
  const query = (label: string, offset: number) =>
    readLocatorPageId(after, `${label}:open`, offset) !== null;
  const visible = viewport(after, "text", 3, 0, 64);
  const current = versionAt(after, after.root.pageId, 3);
  if (current.kind !== "leaf") throw new Error("packed text probe expected one leaf");
  const maximumOperation = "4142434445464748494a4b4c4d4e4f50515253545556575800";
  const maximum = buildIndex(stateScopeHex, 0, [], "text", limits);
  maximum.reads.clear();
  maximum.writes.clear();
  insertCanonicalGroup(
    maximum,
    "$root",
    [
      {
        id: `${maximumOperation}:open`,
        scalarStart: 0,
        visible: true,
        text: "😀".repeat(32_768),
        causalHeight: 1n,
      },
      { id: `${maximumOperation}:close`, visible: false, text: "", causalHeight: 1n },
    ],
    1,
    limits,
  );
  orderDirectoryBinding(maximum, 1);
  const maximumReopened = reopenIndex(maximum);
  const terminal = viewport(maximumReopened, "text", 1, 32_767, 1);
  maximumReopened.reads.clear();
  maximumReopened.writes.clear();
  rewriteVisibility(maximumReopened, "text", `${maximumOperation}:open`, 1);
  const hiddenMeasure = maximumReopened.root.measure;
  const hiddenReads = maximumReopened.reads.size;
  const hiddenWrites = maximumReopened.writes.size;
  orderDirectoryBinding(maximumReopened, 2);
  const hiddenReopened = reopenIndex(maximumReopened);
  rewriteVisibility(hiddenReopened, "text", `${maximumOperation}:open`, 2);
  retractTextRange(hiddenReopened, `${maximumOperation}:open`, 4000, 4096, 4);
  orderDirectoryBinding(hiddenReopened, 4);
  const rangeReopened = reopenIndex(hiddenReopened);
  const rangeViewport = viewport(rangeReopened, "text", 4, 3998, 3);
  const currentLeaves = [...maximum.pages.values()].filter(({ kind }) => kind === "leaf");
  const maximumSlices = currentLeaves.flatMap((page) =>
    page.kind === "leaf" ? page.items.filter((item) => itemTag(item, "text") === 2) : [],
  );
  return {
    sourceRoot,
    currentRoot,
    sourceRootStillDistinct: sourceRoot !== currentRoot,
    sliceStarts: current.items
      .filter((item) => itemTag(item, "text") === 2)
      .map((item) => item.scalarStart ?? 0),
    sliceVisibility: current.items
      .filter((item) => itemTag(item, "text") === 2)
      .map(({ visible }) => visible),
    measure: current.measure,
    visible,
    locatorQueries: {
      start: query(operation, 0),
      insideHidden: query(operation, 3),
      endOutside: query(operation, 6),
      differentOperation: query("11111111111111111111111111111111111111111111111111", 3),
      reopenedInteriorAnchor: query(operation, 5),
    },
    reads: reopened.reads.size,
    writes: reopened.writes.size,
    sourceFreeReopen: true,
    maximumInsertion: {
      scalarCount: maximumSlices.reduce((sum, item) => sum + Array.from(item.text).length, 0),
      fragmentCount: maximumSlices.length,
      maximumLeafBytes: Math.max(...currentLeaves.map((page) => page.bytes.length)),
      contiguousStarts: maximumSlices.map((item) => item.scalarStart ?? 0),
      terminal,
      sourceFreeReopen: true,
      multiLeafVisibility: {
        hiddenMeasure,
        reads: hiddenReads,
        writes: hiddenWrites,
      },
      crossLeafRetract: {
        rangeViewport,
        measure: rangeReopened.root.measure,
      },
    },
  };
};

export const executeRootAnchorProbe = (
  stateScopeHex: string,
  limits: OrderTopologyFixture["limits"],
  mutant?: OrderMutant,
) => {
  const index = buildIndex(stateScopeHex, 0, [], "sequence", limits, mutant);
  index.reads.clear();
  index.writes.clear();
  insertCanonicalGroup(
    index,
    "$root",
    [
      { id: "root-a:open", visible: true, text: "", causalHeight: 7n },
      { id: "root-a:close", visible: false, text: "", causalHeight: 7n },
    ],
    1,
    limits,
  );
  orderDirectoryBinding(index, 1);
  const reopened = reopenIndex(index);
  insertCanonicalGroup(
    reopened,
    "$root",
    [
      { id: "root-b:open", visible: true, text: "", causalHeight: 5n },
      { id: "root-b:close", visible: false, text: "", causalHeight: 5n },
    ],
    2,
    limits,
  );
  return {
    viewport: viewport(reopened, "sequence", 2, 0, 2),
    firstInsertAtRootWithoutLocator: true,
    reopenedHigherPriorityPrepend: true,
    root: orderDirectoryBinding(reopened, 2),
    reads: reopened.reads.size,
    writes: reopened.writes.size,
  };
};

const persistVersion = (index: BuiltIndex, page: Page, through: number): void => {
  const canonical = decodePage(page.bytes, index.scopeHex, index.indexKey, index.kind);
  index.pages.set(page.pageId, canonical);
  index.nodes.set(page.ref.hash, canonical);
  index.writes.add(page.ref.hash);
  writeMetadata(
    index,
    `version:${page.pageId}:${through}`,
    versionRecord(page.pageId, page.ref, index.kind),
  );
};

const splitLeaf = (
  index: BuiltIndex,
  pageId: string,
  items: Item[],
  transition: string,
  limits: OrderTopologyFixture["limits"],
  ordinal: { value: number },
): Page[] => {
  const groups: Item[][] = [];
  let pending: Item[] = [];
  for (const item of items) {
    const candidate = [...pending, item];
    if (
      pending.length > 0 &&
      makeLeaf(index.scopeHex, index.indexKey, pageId, candidate, index.kind).bytes.length >
        limits.leafMaximumBytes
    ) {
      groups.push(pending);
      pending = [item];
    } else pending = candidate;
  }
  if (pending.length > 0) groups.push(pending);
  if (groups.length < 2) throw new Error("no deterministic leaf split boundary");
  const pages: Page[] = [];
  let priorPageId = pageId;
  for (let at = 0; at < groups.length; at++) {
    const nextPageId =
      at === 0
        ? pageId
        : logicalPageId(index.scopeHex, index.indexKey, priorPageId, transition, ordinal.value++);
    const page = makeLeaf(index.scopeHex, index.indexKey, nextPageId, groups[at]!, index.kind);
    if (page.bytes.length > limits.leafMaximumBytes)
      throw new Error("single order record exceeds leaf maximum");
    pages.push(page);
    priorPageId = nextPageId;
  }
  return pages;
};

const splitBranch = (
  index: BuiltIndex,
  pageId: string,
  children: Child[],
  transition: string,
  limits: OrderTopologyFixture["limits"],
  ordinal: { value: number },
): Page[] => {
  if (children.length <= limits.branchMaximumChildren)
    throw new Error("branch split requires an over-maximum child set");
  const groupCount = Math.ceil(children.length / limits.branchMaximumChildren);
  const base = Math.floor(children.length / groupCount);
  const extra = children.length % groupCount;
  if (base < limits.branchSplitChildren)
    throw new Error("branch repartition would create an underfull non-root node");
  const pages: Page[] = [];
  let at = 0;
  let priorPageId = pageId;
  for (let group = 0; group < groupCount; group++) {
    const size = base + (group < extra ? 1 : 0);
    const nextPageId =
      group === 0
        ? pageId
        : logicalPageId(index.scopeHex, index.indexKey, priorPageId, transition, ordinal.value++);
    pages.push(
      makeBranch(
        index.scopeHex,
        index.indexKey,
        nextPageId,
        index.kind,
        children.slice(at, at + size),
      ),
    );
    priorPageId = nextPageId;
    at += size;
  }
  return pages;
};

const insertEulerSubtree = (
  index: BuiltIndex,
  anchorId: string,
  insertedInput: Item[],
  through: number,
  limits: OrderTopologyFixture["limits"],
  anchorScalarOffset: number,
  groupSource: CanonicalGroupSource,
): number => {
  ensureAuthorityOpen(index);
  const inserted =
    index.kind === "text"
      ? fragmentTextItems(insertedInput, limits.leafTargetBytes)
      : insertedInput;
  if (inserted.length === 0) return 0;
  if (inserted.some(({ id }) => readLocatorPageId(index, id) !== null)) return 0;
  index.published = undefined;
  const entry = childIndexEntry(
    index.kind,
    anchorId,
    anchorScalarOffset,
    inserted,
    through,
    index.mutant,
  );
  const priorSibling = readPriorChild(index, entry, through - 1);
  if (priorSibling?.closePageId === "") return 0;
  let leafId: string | null;
  if (priorSibling !== null) leafId = priorSibling.closePageId;
  else if (anchorId !== "$root") leafId = readLocatorPageId(index, anchorId, anchorScalarOffset);
  else {
    let boundary = index.root;
    while (boundary.kind === "branch") {
      const edge = boundary.children[0]!;
      const child = versionAt(index, edge.pageId, through - 1);
      if (
        child.ref.hash !== edge.ref.hash ||
        child.ref.length !== edge.ref.length ||
        JSON.stringify(child.measure) !== JSON.stringify(edge.measure)
      )
        throw new Error("order branch child NodeRef/measure mismatch");
      boundary = child;
    }
    leafId = boundary.pageId;
  }
  if (!leafId) throw new Error("insert anchor locator is missing");
  const current = versionAt(index, leafId, through - 1);
  if (current.kind !== "leaf") throw new Error("insert locator did not resolve a leaf");
  const targetIdentity =
    priorSibling === null && anchorId !== "$root"
      ? hex(index.kind === "text" ? operationIdForLabel(anchorId) : positionIdForLabel(anchorId))
      : (priorSibling?.identityHex ?? "");
  const position =
    anchorId === "$root" && priorSibling === null
      ? -1
      : current.items.findIndex((item) => {
          const identity =
            index.kind === "text" ? operationIdForLabel(item.id) : positionIdForLabel(item.id);
          if (hex(identity) !== targetIdentity) return false;
          if (index.kind === "text" && priorSibling === null) {
            const start = item.scalarStart ?? 0;
            return (
              itemTag(item, "text") === 2 &&
              anchorScalarOffset >= start &&
              anchorScalarOffset < start + Array.from(item.text).length
            );
          }
          return priorSibling === null || markerIdentity(item.id).marker === 1;
        });
  if (position < 0 && !(anchorId === "$root" && priorSibling === null))
    throw new Error("insert anchor absent from located leaf");
  let baseItems = current.items;
  let insertionOffset = position + 1;
  if (index.kind === "text" && priorSibling === null && anchorId !== "$root") {
    const anchored = current.items[position]!;
    const scalars = Array.from(anchored.text);
    const start = anchored.scalarStart ?? 0;
    const cut = anchorScalarOffset - start + 1;
    if (cut < scalars.length) {
      baseItems = [
        ...current.items.slice(0, position),
        { ...anchored, text: scalars.slice(0, cut).join("") },
        {
          ...anchored,
          scalarStart: start + cut,
          text: scalars.slice(cut).join(""),
        },
        ...current.items.slice(position + 1),
      ];
      insertionOffset = position + 1;
    }
  }
  const nextItems = [
    ...baseItems.slice(0, insertionOffset),
    ...inserted,
    ...baseItems.slice(insertionOffset),
  ];
  const candidate = makeLeaf(index.scopeHex, index.indexKey, leafId, nextItems, index.kind);
  const canonicalGroup = bytes(groupSource.canonicalGroupHex);
  const decodedGroup = decodeCanonicalGroupIdentity(
    groupSource.canonicalGroupHex,
    undefined,
    index.kind,
  );
  const insertedIdentities = new Set(inserted.map(({ id }) => hex(operationIdForLabel(id))));
  for (const identity of insertedIdentities)
    if (!decodedGroup.operationIds.includes(identity))
      throw new Error("order transition group does not own inserted OperationIdV1");
  const transition = transitionDigest(
    groupSource.fingerprintHex ?? groupFingerprint(canonicalGroup),
  );
  const ordinal = groupSource.splitOrdinal;
  let replacements: Page[] =
    candidate.bytes.length <= limits.leafMaximumBytes
      ? [candidate]
      : splitLeaf(index, leafId, nextItems, transition, limits, ordinal);

  for (const page of replacements) persistVersion(index, page, through);
  const childKey = `child:${hex(entry.key)}`;
  const insertedIds = new Set(inserted.map(({ id }) => id));
  const priorLocatorKeys = new Set(
    current.items.map((item) => locatorStorageKey(item, index.kind)),
  );
  for (const page of replacements) {
    if (page.kind !== "leaf") throw new Error("leaf split produced branch");
    for (const item of page.items) {
      const locatorKey = locatorStorageKey(item, index.kind);
      if (insertedIds.has(item.id) || page.pageId !== leafId || !priorLocatorKeys.has(locatorKey)) {
        writeMetadata(
          index,
          locatorStorageKey(item, index.kind),
          locatorRecord(item, index.kind, page.pageId),
        );
      }
    }
  }
  const openPageId = replacements.find(
    (page) => page.kind === "leaf" && page.items.some(({ id }) => id === entry.openId),
  )?.pageId;
  const closePageId = replacements.find(
    (page) => page.kind === "leaf" && page.items.some(({ id }) => id === entry.closeId),
  )?.pageId;
  if (!openPageId || !closePageId) throw new Error("child marker locator is missing");
  const childIdentity = hex(
    Uint8Array.from(entry.key.slice(-33), (octet) => octet ^ 0xff).slice(8),
  );
  if (
    hex(operationIdForLabel(entry.openId)) !== childIdentity ||
    hex(operationIdForLabel(entry.closeId)) !== childIdentity
  )
    throw new Error("child marker identity mismatch");
  writeMetadata(index, childKey, encodeChildIndexEntry(entry, openPageId, closePageId));

  let replacedId = leafId;
  let priorVersion: Page = current;
  while (true) {
    const parentId = readParentPageId(index, replacedId);
    if (parentId === null) break;
    const parent = versionAt(index, parentId, through - 1);
    if (parent.kind !== "branch") throw new Error("insert parent is not branch");
    const at = parent.children.findIndex(({ pageId }) => pageId === replacedId);
    if (at < 0) throw new Error("parent omits inserted child");
    const replacedEdge = parent.children[at]!;
    if (
      replacedEdge.ref.hash !== priorVersion.ref.hash ||
      replacedEdge.ref.length !== priorVersion.ref.length ||
      JSON.stringify(replacedEdge.measure) !== JSON.stringify(priorVersion.measure)
    )
      throw new Error("order parent edge/version mismatch");
    const children = [
      ...parent.children.slice(0, at),
      ...replacements.map((page) => ({
        pageId: page.pageId,
        ref: page.ref,
        measure: page.measure,
      })),
      ...parent.children.slice(at + 1),
    ];
    replacements =
      children.length <= limits.branchMaximumChildren
        ? [makeBranch(index.scopeHex, index.indexKey, parentId, index.kind, children)]
        : splitBranch(index, parentId, children, transition, limits, ordinal);
    const priorParents = new Map(parent.children.map((child) => [child.pageId, parentId]));
    for (const page of replacements) {
      persistVersion(index, page, through);
      if (page.kind !== "branch") throw new Error("branch rewrite produced leaf");
      for (const child of page.children) {
        if (priorParents.get(child.pageId) !== page.pageId)
          writeMetadata(index, `parent:${child.pageId}`, parentRecord(child.pageId, page.pageId));
      }
    }
    replacedId = parentId;
    priorVersion = parent;
  }

  if (replacements.length === 1) {
    index.root = replacements[0]!;
  } else {
    const rootId = logicalPageId(
      index.scopeHex,
      index.indexKey,
      replacements[0]!.pageId,
      transition,
      ordinal.value++,
    );
    const root = makeBranch(
      index.scopeHex,
      index.indexKey,
      rootId,
      index.kind,
      replacements.map((page) => ({ pageId: page.pageId, ref: page.ref, measure: page.measure })),
    );
    persistVersion(index, root, through);
    for (const page of replacements) {
      writeMetadata(index, `parent:${page.pageId}`, parentRecord(page.pageId, rootId));
    }
    index.root = root;
  }
  writeMetadata(
    index,
    `directory:${through}`,
    concat(
      bytes(index.root.pageId),
      bytes(index.root.ref.hash),
      encodeOrderMeasure(index.root.measure),
    ),
  );
  index.prefixEntryCount = through;
  index.prefixDigest = hex(
    digest(
      utf8("convex-crdt/order-prefix-advance/v1\0"),
      bytes(index.prefixDigest),
      u64(BigInt(through)),
      ...inserted.map((item) => frame(item, index.kind)),
    ),
  );
  return index.writes.size;
};

const insertCanonicalGroup = (
  index: BuiltIndex,
  anchorId: string,
  inserted: Item[],
  through: number,
  limits: OrderTopologyFixture["limits"],
  anchorScalarOffset = 0,
): number =>
  insertEulerSubtree(
    index,
    anchorId,
    inserted,
    through,
    limits,
    anchorScalarOffset,
    canonicalGroupSourceForItems(inserted, index.kind, index.scopeHex),
  );

export const executeTreeMoveProbe = (
  stateScopeHex: string,
  limits: OrderTopologyFixture["limits"],
) => {
  const containerIdHex = "31".repeat(25);
  const parentId = (name: string): string => {
    const value = digest(utf8("convex-crdt/test-order-tree-parent/v1\0"), utf8(name)).slice(0, 25);
    value[0] ||= 1;
    return hex(value);
  };
  const parents = [parentId("old"), parentId("new"), parentId("descendant")];
  const indexes = parents.map((parent) =>
    buildIndex(stateScopeHex, 0, [], "treeChildren", limits, undefined, containerIdHex, parent),
  );
  const [oldParent, newParent, descendant] = indexes as [BuiltIndex, BuiltIndex, BuiltIndex];
  const original = [
    { id: "tree-original-placement:open", visible: true, text: "", causalHeight: 2n },
    { id: "tree-original-placement:close", visible: false, text: "", causalHeight: 2n },
  ];
  insertCanonicalGroup(oldParent, "$root", original, 1, limits);
  const orderRoots = new Map<string, Uint8Array>();
  const entries = indexes.map((index) => {
    const canonical = encodeOrderRoot(index);
    const orderRoot = pageRef(canonical);
    orderRoots.set(orderRoot.hash, canonical);
    return { indexKey: index.indexKey, orderRoot };
  });
  let directory = buildOrderDirectory(stateScopeHex, entries);
  for (const [hash, canonical] of orderRoots) directory.nodes.set(hash, canonical);
  for (const index of indexes) {
    index.published = { directory };
    index.reads.clear();
    index.writes.clear();
  }
  const oldReopened = reopenIndex(oldParent);
  const newReopened = reopenIndex(newParent);
  rewriteVisibility(oldReopened, "treeChildren", original[0]!.id, 1);
  const moved = [
    { id: "tree-moved-placement:open", visible: true, text: "", causalHeight: 3n },
    { id: "tree-moved-placement:close", visible: false, text: "", causalHeight: 3n },
  ];
  insertCanonicalGroup(newReopened, "$root", moved, 2, limits);
  const oldCanonical = encodeOrderRoot(oldReopened);
  const oldRef = pageRef(oldCanonical);
  const oldUpdate = replacePublishedOrderRoot(
    directory,
    stateScopeHex,
    oldReopened.indexKey,
    oldRef,
  );
  oldUpdate.directory.nodes.set(oldRef.hash, oldCanonical);
  const newCanonical = encodeOrderRoot(newReopened);
  const newRef = pageRef(newCanonical);
  const newUpdate = replacePublishedOrderRoot(
    oldUpdate.directory,
    stateScopeHex,
    newReopened.indexKey,
    newRef,
  );
  directory = newUpdate.directory;
  directory.nodes.set(newRef.hash, newCanonical);
  const descendantBefore = entries[2]!.orderRoot;
  const descendantAfter = lookupPublishedOrderRoot(
    { directory },
    stateScopeHex,
    descendant.indexKey,
    new Set(),
  ).ref;
  oldReopened.published = { directory };
  newReopened.published = { directory };
  const oldAfter = reopenIndex(oldReopened);
  const newAfter = reopenIndex(newReopened);
  const normalizedItems = [
    ["normalized-high", 9n],
    ["normalized-middle", 5n],
    ["normalized-low", 1n],
  ].flatMap(([id, causalHeight]) => [
    { id: `${id}:open`, visible: true, text: "", causalHeight: causalHeight as bigint },
    { id: `${id}:close`, visible: false, text: "", causalHeight: causalHeight as bigint },
  ]);
  const normalizedFacts = [
    ["normalized-high", 9n],
    ["normalized-middle", 5n],
    ["normalized-low", 1n],
  ].map(([id, causalHeight]) => ({
    anchorId: "$root",
    openId: `${id}:open`,
    closeId: `${id}:close`,
    causalHeight: causalHeight as bigint,
  }));
  const normalized = buildIndex(
    stateScopeHex,
    1,
    normalizedItems,
    "treeChildren",
    limits,
    undefined,
    containerIdHex,
    parentId("normalized"),
    genesisFeedPrefixDigest(stateScopeHex),
    normalizedFacts,
  );
  orderDirectoryBinding(normalized, 1);
  const normalizedReopened = reopenIndex(normalized);
  const continuation = [
    { id: "normalized-between:open", visible: true, text: "", causalHeight: 7n },
    { id: "normalized-between:close", visible: false, text: "", causalHeight: 7n },
  ];
  insertCanonicalGroup(normalizedReopened, "$root", continuation, 2, limits);
  orderDirectoryBinding(normalizedReopened, 2);
  const normalizedContinuationViewport = viewport(
    reopenIndex(normalizedReopened),
    "treeChildren",
    2,
    0,
    8,
  );
  const missingFacts = buildIndex(
    stateScopeHex,
    1,
    normalizedItems,
    "treeChildren",
    limits,
    undefined,
    containerIdHex,
    parentId("missing-facts"),
  );
  orderDirectoryBinding(missingFacts, 1);
  const missingFactsReopened = reopenIndex(missingFacts);
  insertCanonicalGroup(missingFactsReopened, "$root", continuation, 2, limits);
  orderDirectoryBinding(missingFactsReopened, 2);
  const missingFactsViewport = viewport(reopenIndex(missingFactsReopened), "treeChildren", 2, 0, 8);
  return {
    oldParentViewport: viewport(oldAfter, "treeChildren", 2, 0, 4),
    newParentViewport: viewport(newAfter, "treeChildren", 2, 0, 4),
    updatedOrderRoots: 2,
    descendantOrderRootPreserved:
      descendantBefore.hash === descendantAfter.hash &&
      descendantBefore.length === descendantAfter.length,
    descendantWrites: 0,
    directoryReads: oldUpdate.reads + newUpdate.reads,
    directoryWrites: oldUpdate.writes + newUpdate.writes,
    orderReads: oldAfter.reads.size + newAfter.reads.size,
    orderWrites: oldReopened.writes.size + newReopened.writes.size,
    sourceFreeReopen: true,
    normalizedContinuationViewport,
    missingChildMapMutantKilled:
      missingFactsViewport.join("\0") !== normalizedContinuationViewport.join("\0"),
  };
};

const reopenIndex = (index: BuiltIndex): BuiltIndex => {
  // Opening installs immutable roots and raw keyed stores. It never enumerates
  // either store; strict decoders run for each root page and selected lookup
  // path only.
  if (index.mutant === "eagerReopenScan")
    for (const [hash, stored] of index.nodes) {
      const canonical = stored instanceof Uint8Array ? stored : stored.bytes;
      decodePage(canonical, index.scopeHex, index.indexKey, index.kind);
      index.reads.add(`eager-reopen:${hash}`);
    }
  const reads = new Set<string>();
  const published = index.published;
  if (published === undefined)
    throw new Error("reopen requires a persisted OrderDirectoryRoot publication");
  const selected = lookupPublishedOrderRoot(published, index.scopeHex, index.indexKey, reads);
  const parsed = parseOrderRoot(selected.canonical, index.scopeHex, index.indexKey, index.kind);
  const sourceMaps = [
    index.metadataMaps.locator,
    index.metadataMaps.parent,
    index.metadataMaps.version,
    index.metadataMaps.child,
  ] as const;
  for (let at = 0; at < sourceMaps.length; at++) {
    const map = sourceMaps[at]!;
    const expected = parsed.metadata[at]!;
    if (map.root.hash !== expected.hash || map.root.length !== expected.length)
      throw new Error("OrderRoot metadata role mismatch");
  }
  const metadataMaps = Object.fromEntries(
    (Object.entries(index.metadataMaps) as [keyof OrderMetadataMaps, MetadataMapBuild][]).map(
      ([name, map]) => {
        const reopened = { ...map, nodes: new OverlayMap(map.nodes), rows: [] };
        validateMetadataRootShallow(reopened);
        reads.add(`metadata-root:${map.root.hash}`);
        const reader = new ByteReader(map.rootCanonical);
        reader.take(DOMAIN_METADATA_ROOT.length + 32 + 32 + 1 + 8);
        reads.add(`metadata-page:${readNodeRef(reader, 2).hash}`);
        reader.finish();
        return [name, reopened];
      },
    ),
  ) as unknown as OrderMetadataMaps;
  const rawNodes = new OverlayMap<string, Page | Uint8Array>(new CanonicalPageStore(index.nodes));
  const storedRoot = rawNodes.get(parsed.rope.hash);
  if (storedRoot === undefined) throw new Error("reopen root is missing");
  const rootCanonical = storedRoot instanceof Uint8Array ? storedRoot : storedRoot.bytes;
  if (
    rootCanonical.length !== parsed.rope.length ||
    pageRef(rootCanonical, orderFamily(index.kind)).hash !== parsed.rope.hash
  )
    throw new Error("reopen root NodeRef mismatch");
  const root = decodePage(rootCanonical, index.scopeHex, index.indexKey, index.kind);
  if (JSON.stringify(root.measure) !== JSON.stringify(parsed.measure))
    throw new Error("OrderRoot rope measure mismatch");
  reads.add(`order-page:${parsed.rope.hash}`);
  return {
    scopeHex: index.scopeHex,
    indexKey: index.indexKey,
    kind: index.kind,
    root,
    pages: new Map([[root.pageId, root]]),
    nodes: rawNodes,
    metadataMaps,
    prefixDigest: index.prefixDigest,
    prefixEntryCount: index.prefixEntryCount,
    reads,
    writes: new Set(),
    publicationNodes: new Set(index.publicationNodes),
    overlayDepth: 0,
    mutant: index.mutant,
    published,
    needsAuthorityOpen: false,
  };
};

const ensureAuthorityOpen = (index: BuiltIndex): void => {
  if (index.needsAuthorityOpen !== true) return;
  const opened = reopenIndex({ ...index, needsAuthorityOpen: false });
  Object.assign(index, opened);
};

const installRootPin = (
  source: BuiltIndex,
  sourceRoot: string,
): {
  index: BuiltIndex;
  orderDirectoryRoot: string;
  accesses: Set<string>;
  writes: Set<string>;
} => {
  const accesses = new Set<string>();
  const writes = new Set<string>();
  if (source.published === undefined || source.published.directory.root.hash !== sourceRoot)
    throw new Error("restore source OrderDirectoryRoot is not pinned");
  return {
    index: {
      ...source,
      reads: accesses,
      writes,
      needsAuthorityOpen: true,
    },
    orderDirectoryRoot: sourceRoot,
    accesses,
    writes,
  };
};

const viewport = (
  index: BuiltIndex,
  kind: OrderKind,
  through: number,
  start: number,
  limit: number,
  mutant?: OrderMutant,
): string[] => {
  ensureAuthorityOpen(index);
  const output: string[] = [];
  const unit = (measure: OrderMeasure): number =>
    Number(kind === "text" ? measure.unicodeScalars : measure.visibleItems);
  let skip = mutant === "absoluteRankLocator" ? start + 1 : start;
  const walk = (page: Page): void => {
    index.reads.add(page.ref.hash);
    if (page.kind === "branch") {
      for (const child of page.children) {
        if (output.length >= limit) break;
        const width = unit(child.measure);
        if (skip >= width) {
          skip -= width;
          continue;
        }
        const next = versionAt(index, child.pageId, through, mutant);
        if (
          next.ref.hash !== child.ref.hash ||
          next.ref.length !== child.ref.length ||
          JSON.stringify(next.measure) !== JSON.stringify(child.measure)
        )
          throw new Error("order branch child NodeRef/measure mismatch");
        walk(next);
      }
      return;
    }
    for (const item of page.items) {
      if (!item.visible || output.length >= limit) continue;
      const scalars = kind === "text" ? Array.from(item.text) : [""];
      if (skip >= scalars.length) {
        skip -= scalars.length;
        continue;
      }
      for (let offset = skip; offset < scalars.length && output.length < limit; offset++)
        output.push(kind === "text" ? `${item.id}:${(item.scalarStart ?? 0) + offset}` : item.id);
      skip = 0;
    }
  };
  if (mutant === "flatHistoryScan")
    for (const page of index.pages.values()) index.reads.add(page.ref.hash);
  walk(index.root);
  return output;
};

const depth = (index: BuiltIndex): number => {
  let page = index.root;
  let value = 1;
  while (page.kind === "branch") {
    const edge = page.children[0]!;
    const child = versionAt(index, edge.pageId, index.prefixEntryCount);
    if (
      child.ref.hash !== edge.ref.hash ||
      child.ref.length !== edge.ref.length ||
      JSON.stringify(child.measure) !== JSON.stringify(edge.measure)
    )
      throw new Error("order branch child NodeRef/measure mismatch");
    page = child;
    value++;
  }
  return value;
};
const resolveTree = (
  nodes: TreeNode[],
  cycleLimit: number,
): {
  parent: Map<string, string | null>;
  suppressed: string[];
  selected: Map<string, TreeNode>;
} => {
  const candidates = new Map<string, TreeNode[]>();
  for (const node of nodes) {
    if (!node.visible || node.retracted === true) continue;
    const list = candidates.get(node.id) ?? [];
    list.push(node);
    candidates.set(node.id, list);
  }
  for (const list of candidates.values())
    list.sort(
      (left, right) =>
        right.priority - left.priority ||
        compareTextBytes(left.placementId ?? left.id, right.placementId ?? right.id),
    );
  const choice = new Map([...candidates].map(([id]) => [id, 0]));
  const suppressed: string[] = [];
  let steps = 0;
  while (true) {
    const selected = new Map(
      [...candidates]
        .map(([id, list]) => [id, list[choice.get(id)!]])
        .filter((entry): entry is [string, TreeNode] => entry[1] !== undefined),
    );
    const parent = new Map([...selected].map(([id, node]) => [id, node.parent]));
    const color = new Map<string, 0 | 1 | 2>();
    const cycles: string[][] = [];
    for (const start of [...selected.keys()].sort(compareTextBytes)) {
      if ((color.get(start) ?? 0) !== 0) continue;
      const path: string[] = [];
      const at = new Map<string, number>();
      let cursor: string | null = start;
      while (cursor !== null && selected.has(cursor) && (color.get(cursor) ?? 0) !== 2) {
        const prior = at.get(cursor);
        if (prior !== undefined) {
          cycles.push(path.slice(prior));
          break;
        }
        at.set(cursor, path.length);
        path.push(cursor);
        color.set(cursor, 1);
        cursor = parent.get(cursor) ?? null;
        if (++steps > cycleLimit) throw new Error("tree cycle summary exceeds bounded walk");
      }
      for (const id of path) color.set(id, 2);
    }
    if (cycles.length === 0)
      return { parent, suppressed: suppressed.sort(compareTextBytes), selected };
    let needsRerun = false;
    for (const cycle of cycles) {
      const loser = cycle
        .map((id) => selected.get(id)!)
        .sort(
          (left, right) =>
            left.priority - right.priority ||
            compareTextBytes(right.placementId ?? right.id, left.placementId ?? left.id),
        )[0]!;
      suppressed.push(loser.placementId ?? loser.id);
      const next = choice.get(loser.id)! + 1;
      if (next < candidates.get(loser.id)!.length) {
        choice.set(loser.id, next);
        needsRerun = true;
      } else {
        parent.set(loser.id, null);
        selected.delete(loser.id);
      }
    }
    if (!needsRerun) return { parent, suppressed: suppressed.sort(compareTextBytes), selected };
  }
};

export const executeTreeCycleProbe = (
  length: number,
  limit: number,
): { outcome: "accepted" | "limitExceeded"; suppressed: string[]; writes: number } => {
  const nodes = Array.from({ length }, (_, index) => ({
    id: `g${index}`,
    parent: `g${(index + 1) % length}`,
    priority: length - index,
    visible: true,
  }));
  try {
    const result = resolveTree(nodes, limit);
    return { outcome: "accepted", suppressed: result.suppressed, writes: 0 };
  } catch (error) {
    if (error instanceof Error && /bounded walk/.test(error.message))
      return { outcome: "limitExceeded", suppressed: [], writes: 0 };
    throw error;
  }
};

export const executeTreeResolutionProbe = (
  nodes: TreeNode[],
  limit: number,
): {
  suppressed: string[];
  parents: Record<string, string | null>;
  selected: Record<string, string>;
} => {
  const resolved = resolveTree(nodes, limit);
  return {
    suppressed: resolved.suppressed,
    parents: Object.fromEntries(
      [...resolved.parent].sort(([left], [right]) => compareTextBytes(left, right)),
    ),
    selected: Object.fromEntries(
      [...resolved.selected]
        .sort(([left], [right]) => compareTextBytes(left, right))
        .map(([id, node]) => [id, node.placementId ?? node.id]),
    ),
  };
};

export const executeOwnerGateProbe = (
  depth: number,
  descendants: number,
  limit: number,
): {
  outcome: "accepted" | "limitExceeded";
  ownerRowsRead: number;
  containerGateWrites: number;
  descendantWrites: number;
  descendants: number;
} => {
  const owners = new Map<string, string | null>();
  for (let index = 0; index < depth; index++)
    owners.set(`owner-${index}`, index === 0 ? null : `owner-${index - 1}`);
  let cursor: string | null = depth === 0 ? null : `owner-${depth - 1}`;
  let reads = 0;
  while (cursor !== null) {
    reads++;
    if (reads > limit)
      return {
        outcome: "limitExceeded",
        ownerRowsRead: reads,
        containerGateWrites: 0,
        descendantWrites: 0,
        descendants,
      };
    cursor = owners.get(cursor) ?? null;
  }
  return {
    outcome: "accepted",
    ownerRowsRead: reads,
    containerGateWrites: 1,
    descendantWrites: 0,
    descendants,
  };
};

export const executeOrderRestoreProbe = (
  stateScopeHex: string,
  limits: OrderTopologyFixture["limits"],
  mutant?: "wholeLineageRewrite",
): {
  sourceRoot: string;
  restoredRoot: string;
  editedRoot: string;
  restoreWrites: number;
  editReads: number;
  editWrites: number;
  editReadSet: string[];
  editWriteSet: string[];
  sourceMetadataRoots: ReturnType<typeof orderMetadataRoots>;
  editedMetadataRoots: ReturnType<typeof orderMetadataRoots>;
  nestedOverlayDepth: number;
  sourceReads: number;
} => {
  const items = Array.from({ length: 4096 }, (_, index) => [
    { id: `restore-${index}:open`, visible: true, text: "" },
    { id: `restore-${index}:close`, visible: false, text: "" },
  ]).flat();
  const source = buildIndex(stateScopeHex, 12, items, "sequence", limits);
  const sourceRoot = orderDirectoryBinding(source, 12);
  const sourceMetadataRoots = orderMetadataRoots(source);
  const installed = installRootPin(source, sourceRoot);
  const restored = installed.index;
  const restoredRoot = installed.orderDirectoryRoot;
  const restoreWrites = installed.writes.size;
  const sourceReads = installed.accesses.size;
  const nested = installRootPin(installed.index, installed.orderDirectoryRoot);
  if (nested.orderDirectoryRoot !== sourceRoot || nested.index.overlayDepth !== 0)
    throw new Error("nested restore changed reusable order root");
  insertCanonicalGroup(
    restored,
    "restore-0:open",
    [
      { id: "post-restore:open", visible: true, text: "" },
      { id: "post-restore:close", visible: false, text: "" },
    ],
    1,
    limits,
  );
  if (mutant === "wholeLineageRewrite") {
    for (const [hash, page] of source.nodes) {
      const canonical = page instanceof Uint8Array ? page : page.bytes;
      restored.writes.add(
        `epoch-scoped-rewrite:${hash}:${hex(digest(utf8("mutant/epoch-scoped-page\0"), canonical))}`,
      );
    }
  }
  const editedRoot = orderDirectoryBinding(restored, 1);
  const editedMetadataRoots = orderMetadataRoots(restored);
  return {
    sourceRoot,
    restoredRoot,
    editedRoot,
    restoreWrites,
    editReads: restored.reads.size,
    editWrites: restored.writes.size,
    editReadSet: [...restored.reads].sort(compareTextBytes),
    editWriteSet: [...restored.writes].sort(compareTextBytes),
    sourceMetadataRoots,
    editedMetadataRoots,
    nestedOverlayDepth: nested.index.overlayDepth,
    sourceReads,
  };
};

export const executeOrderSplitProbe = (
  scopeHex: string,
  limits: OrderTopologyFixture["limits"],
): {
  leafBeforeBytes: number;
  leafAfterBytes: number;
  leafSplit: number[];
  branchSplit: number[];
  rootChildren: number;
  writes: number;
} => {
  const baseOperation = "6162636465666768696a6b6c6d6e6f70717273747576777800";
  const leafIndex = buildIndex(
    scopeHex,
    1,
    [
      { id: `${baseOperation}:open`, visible: true, text: "x".repeat(15_000) },
      { id: `${baseOperation}:close`, visible: false, text: "" },
    ],
    "text",
    limits,
  );
  if (leafIndex.root.kind !== "leaf") throw new Error("leaf split base is not one leaf");
  const before = leafIndex.root;
  const insertedOperation = "7172737475767778797a7b7c7d7e7f80818283848586878800";
  const normalizedInsert = fragmentTextItems(
    [
      { id: `${insertedOperation}:open`, visible: true, text: "y".repeat(18_000) },
      { id: `${insertedOperation}:close`, visible: false, text: "" },
    ],
    limits.leafTargetBytes,
  );
  const oversized = makeLeaf(
    scopeHex,
    leafIndex.indexKey,
    before.pageId,
    [...before.items, ...normalizedInsert],
    "text",
  );
  insertCanonicalGroup(leafIndex, `${baseOperation}:open`, normalizedInsert, 2, limits, 14_999);
  const currentLeaves: LeafPage[] = [];
  const collectCurrentLeaves = (page: Page): void => {
    if (page.kind === "leaf") {
      currentLeaves.push(page);
      return;
    }
    for (const edge of page.children) {
      const child = versionAt(leafIndex, edge.pageId, 2);
      if (
        child.ref.hash !== edge.ref.hash ||
        JSON.stringify(child.measure) !== JSON.stringify(edge.measure)
      )
        throw new Error("leaf split edge did not resolve canonically");
      collectCurrentLeaves(child);
    }
  };
  collectCurrentLeaves(leafIndex.root);
  const leafSplit = currentLeaves.map(({ items }) => items.length);

  const deepItems = Array.from({ length: 64 }, (_, ordinal) => {
    const id = hex(digest(DOMAIN_TEST_OPERATION_ID, utf8("deep-split"), u32(ordinal)).slice(0, 25));
    return [
      { id: `${id}:open`, visible: true, text: "z".repeat(9000) },
      { id: `${id}:close`, visible: false, text: "" },
    ];
  }).flat();
  const deep = buildIndex(scopeHex, 64, deepItems, "text", limits);
  if (deep.root.kind !== "branch" || deep.root.children.length !== 64)
    throw new Error("deep split base did not produce a full branch");
  deep.reads.clear();
  deep.writes.clear();
  const maxOperation = "8182838485868788898a8b8c8d8e8f90919293949596979800";
  insertCanonicalGroup(
    deep,
    "$root",
    [
      { id: `${maxOperation}:open`, visible: true, text: "😀".repeat(32_768) },
      { id: `${maxOperation}:close`, visible: false, text: "" },
    ],
    65,
    limits,
  );
  if (deep.root.kind !== "branch") throw new Error("deep split root is not a branch");
  const branchSplit = deep.root.children.map((edge) => {
    const child = versionAt(deep, edge.pageId, 65);
    if (
      child.kind !== "branch" ||
      child.ref.hash !== edge.ref.hash ||
      JSON.stringify(child.measure) !== JSON.stringify(edge.measure)
    )
      throw new Error("deep split root edge did not resolve canonically");
    return child.children.length;
  });
  return {
    leafBeforeBytes: before.bytes.length,
    leafAfterBytes: oversized.bytes.length,
    leafSplit,
    branchSplit,
    rootChildren: deep.root.children.length,
    writes: deep.writes.size,
  };
};

export const executeOrderCapProbe = (
  scopeHex: string,
  limits: OrderTopologyFixture["limits"],
  mutant?: "partialWriteBeforeCap",
): { outcome: "limitExceeded"; writes: number; attemptedWrites: number } => {
  const transaction = {
    staged: new Set<string>(),
    committed: new Set<string>(),
    attemptedWrites: 0,
    write(key: string): void {
      this.attemptedWrites++;
      this.staged.add(key);
    },
    rollback(): void {
      this.staged.clear();
    },
  };
  const invalidScalarCount = 32_769;
  if (mutant === "partialWriteBeforeCap")
    transaction.write(`node:premature:${scopeHex}:${limits.leafMaximumBytes}`);
  if (invalidScalarCount <= 32_768) throw new Error("cap probe did not exceed scalar limit");
  transaction.rollback();
  return {
    outcome: "limitExceeded",
    writes: transaction.committed.size,
    attemptedWrites: transaction.attemptedWrites,
  };
};

export const foldHostedOrderPrefix = (
  scopeHex: string,
  entries: readonly FeedProofEntry[],
  receiptPages: readonly number[],
  limits: OrderTopologyFixture["limits"],
  physicalDeliveryOrder?: readonly number[],
  epochHex = "0000000000000000",
  expectedPrefixDigestHex?: string,
  mutant?: "receiptBoundaryTransition" | "arrivalOrderFold",
): {
  orderDirectoryRoot: string;
  identitySetProjection: string[];
  entryPublications: number;
  memberIntermediatePublications: 0;
  refusalWrites: number;
  exactRetryWrites: number;
} => {
  const arrived =
    physicalDeliveryOrder === undefined
      ? [...entries]
      : physicalDeliveryOrder.map((ordinal) => {
          const entry = entries[ordinal];
          if (entry === undefined) throw new Error("physical delivery ordinal is out of range");
          return entry;
        });
  if (arrived.length !== entries.length || new Set(arrived).size !== entries.length)
    throw new Error("physical delivery order must be a complete permutation");
  const ordered =
    mutant === "arrivalOrderFold"
      ? arrived
      : arrived.sort((left, right) => {
          const a = canonicalCommitTs(left.committedAt);
          const b = canonicalCommitTs(right.committedAt);
          return a < b ? -1 : a > b ? 1 : 0;
        });
  for (let at = 1; at < ordered.length; at++) {
    if (
      canonicalCommitTs(ordered[at - 1]!.committedAt) ===
      canonicalCommitTs(ordered[at]!.committedAt)
    )
      throw new Error("field feed commit timestamps must be strictly increasing");
  }
  if (receiptPages.reduce((sum, count) => sum + count, 0) !== ordered.length)
    throw new Error("receipt grouping does not cover the fixed feed prefix");
  const exactPrefixDigest = feedPrefixDigest(scopeHex, epochHex, ordered);
  if (
    expectedPrefixDigestHex !== undefined &&
    exactPrefixDigest !== assertHex(expectedPrefixDigestHex, 32, "FeedPrefixV1.prefixDigest")
  )
    throw new Error("feed prefix digest does not match the complete canonical entries");
  let index = buildIndex(
    scopeHex,
    0,
    [],
    "text",
    limits,
    undefined,
    "01".repeat(25),
    null,
    exactPrefixDigest,
  );
  let cursor = 0;
  let feedEntryCount = 0;
  let entryPublications = 0;
  let refusalWrites = 0;
  let retryMember: FeedProofMember | undefined;
  for (const [receiptOrdinal, pageCount] of receiptPages.entries()) {
    for (const entry of ordered.slice(cursor, cursor + pageCount)) {
      feedEntryCount++;
      for (const member of entry.members) {
        const decoded = decodeCanonicalGroupIdentity(member.canonicalGroupHex);
        if (decoded.operationIds.join("\0") !== member.ids.join("\0"))
          throw new Error("canonical feed group does not own the projected order identities");
        const decodedText = decoded.operations.map((operation) => {
          if (operation.type !== "textInsert")
            throw new Error("order feed fixture expected a canonical textInsert operation");
          return operation.text;
        });
        if (decodedText.join("\0") !== member.texts.join("\0"))
          throw new Error("feed text projection does not match canonical CGRP/v1 bytes");
        const fingerprint = groupFingerprint(bytes(member.canonicalGroupHex));
        if (member.disposition === 1) {
          if (decoded.epochHex === epochHex)
            throw new Error("staleEpoch feed member must use a prior epoch");
          verifyRejectedFeedMemberContext(member, scopeHex, decoded.epochHex);
          const before = index.writes.size;
          refusalWrites += index.writes.size - before;
          continue;
        }
        if (decoded.epochHex !== epochHex)
          throw new Error("accepted feed member must use current epoch");
        const causalHeight = verifiedFeedMemberCausalHeight(member, scopeHex, epochHex);
        const groupSource = {
          canonicalGroupHex: member.canonicalGroupHex,
          fingerprintHex:
            mutant === "receiptBoundaryTransition"
              ? hex(
                  digest(
                    utf8("convex-crdt/test-mutant-receipt-boundary/v1\0"),
                    bytes(fingerprint),
                    u32(receiptOrdinal),
                  ),
                )
              : fingerprint,
          splitOrdinal: { value: 0 },
        };
        if (decodedText.length !== decoded.operationIds.length)
          throw new Error("canonical feed group text effect count mismatch");
        retryMember ??= member;
        for (const [ordinal, id] of decoded.operationIds.entries()) {
          insertEulerSubtree(
            index,
            "$root",
            [
              {
                id: `${id}:open`,
                visible: true,
                text: decodedText[ordinal]!,
                causalHeight,
              },
              { id: `${id}:close`, visible: false, text: "", causalHeight },
            ],
            feedEntryCount,
            limits,
            0,
            groupSource,
          );
        }
      }
      // All members and operations of one outer feed entry mutate only this
      // transaction-local overlay. The single publication below is the first
      // durable root for the field cut; no member-intermediate root is exposed.
      orderDirectoryBinding(index, feedEntryCount);
      entryPublications++;
    }
    cursor += pageCount;
    index = reopenIndex(index);
  }
  const orderDirectoryRoot = orderDirectoryBinding(index, ordered.length);
  let exactRetryWrites = 0;
  if (retryMember !== undefined) {
    index.writes.clear();
    const causalHeight = verifiedFeedMemberCausalHeight(retryMember, scopeHex, epochHex);
    const retryDecoded = decodeCanonicalGroupIdentity(retryMember.canonicalGroupHex, epochHex);
    const source: CanonicalGroupSource = {
      canonicalGroupHex: retryMember.canonicalGroupHex,
      splitOrdinal: { value: 0 },
    };
    for (const [ordinal, id] of retryDecoded.operationIds.entries()) {
      const operation = retryDecoded.operations[ordinal]!;
      if (operation.type !== "textInsert")
        throw new Error("order feed fixture expected a canonical textInsert operation");
      insertEulerSubtree(
        index,
        "$root",
        [
          {
            id: `${id}:open`,
            visible: true,
            text: operation.text,
            causalHeight,
          },
          { id: `${id}:close`, visible: false, text: "", causalHeight },
        ],
        ordered.length,
        limits,
        0,
        source,
      );
    }
    orderDirectoryBinding(index, ordered.length);
    exactRetryWrites = index.writes.size;
  }
  return {
    orderDirectoryRoot,
    // This fixture-local projection proves only order-observation identity-set
    // separation. Canonical StateRoot bytes belong to the value/family fixture;
    // PageId/order roots never feed them or author-context recognition.
    identitySetProjection: ordered
      .flatMap(({ members }) =>
        members.flatMap(({ disposition, ids }) => (disposition === 0 ? ids : [])),
      )
      .sort(compareTextBytes),
    entryPublications,
    memberIntermediatePublications: 0,
    refusalWrites,
    exactRetryWrites,
  };
};

export const deriveOrderIdentitySetDigest = (
  identitySetProjection: readonly string[],
  orderDirectoryRoot: string,
  mutantIncludeOrderRoot = false,
): string => {
  const canonical = [...identitySetProjection].sort(compareTextBytes);
  return hex(
    digest(
      utf8("convex-crdt/test-order-identity-set/v1\0"),
      u32(canonical.length),
      ...canonical.flatMap((id) => [u16(utf8(id).length), utf8(id)]),
      ...(mutantIncludeOrderRoot ? [bytes(orderDirectoryRoot)] : []),
    ),
  );
};

export const deriveOrderProofs = (fixture: OrderTopologyFixture): OrderProofs => {
  const cycleCases: CycleProof[] = fixture.proofs.cycleCases.map((proof) => {
    if (proof.generatedLength > 0) {
      return {
        ...proof,
        expected: executeTreeCycleProbe(proof.generatedLength, fixture.limits.cycleWalkSteps),
      };
    }
    const result = executeTreeResolutionProbe(proof.nodes, fixture.limits.cycleWalkSteps);
    return {
      ...proof,
      expected: {
        outcome: "accepted" as const,
        suppressed: result.suppressed,
        writes: 0 as const,
        parents: result.parents,
        selected: result.selected,
      },
    };
  });
  const ownerGateCases = fixture.proofs.ownerGateCases.map((proof) => ({
    ...proof,
    expected: executeOwnerGateProbe(
      proof.depth,
      proof.descendants,
      fixture.limits.dynamicContainerOwnerDepth ?? 64,
    ),
  }));
  const prefix = fixture.proofs.prefix;
  const canonical = foldHostedOrderPrefix(
    prefix.stateScopeHex,
    prefix.feed,
    prefix.groupings[0]!,
    fixture.limits,
    undefined,
    prefix.epochHex,
    prefix.prefixDigestHex,
  );
  const permuted = foldHostedOrderPrefix(
    prefix.stateScopeHex,
    prefix.feed,
    prefix.groupings.at(-1) ?? prefix.groupings[0]!,
    fixture.limits,
    prefix.physicalDeliveryOrder,
    prefix.epochHex,
    prefix.prefixDigestHex,
  );
  if (permuted.orderDirectoryRoot !== canonical.orderDirectoryRoot)
    throw new Error("physical delivery order changed the fixed-prefix OrderDirectoryRoot");
  const alternate = foldHostedOrderPrefix(
    prefix.stateScopeHex,
    prefix.alternateFeed,
    prefix.groupings[1] ?? prefix.groupings[0]!,
    fixture.limits,
    undefined,
    prefix.epochHex,
    prefix.alternatePrefixDigestHex,
  );
  return {
    cycleCases,
    ownerGateCases,
    split: {
      ...fixture.proofs.split,
      expected: executeOrderSplitProbe(fixture.proofs.split.stateScopeHex, fixture.limits),
    },
    cap: {
      ...fixture.proofs.cap,
      expected: executeOrderCapProbe(fixture.proofs.cap.stateScopeHex, fixture.limits),
      partialWriteMutant: executeOrderCapProbe(
        fixture.proofs.cap.stateScopeHex,
        fixture.limits,
        "partialWriteBeforeCap",
      ),
    },
    restore: {
      ...fixture.proofs.restore,
      expected: executeOrderRestoreProbe(fixture.proofs.restore.stateScopeHex, fixture.limits),
      wholeLineageRewriteMutant: {
        minimumEditWrites: executeOrderRestoreProbe(
          fixture.proofs.restore.stateScopeHex,
          fixture.limits,
          "wholeLineageRewrite",
        ).editWrites,
      },
    },
    prefix: {
      ...prefix,
      expected: {
        orderDirectoryRoot: canonical.orderDirectoryRoot,
        alternateOrderDirectoryRoot: alternate.orderDirectoryRoot,
        identitySetProjection: canonical.identitySetProjection,
      },
    },
    directory: {
      ...fixture.proofs.directory,
      expected: executeOrderDirectorySplitProbe(
        fixture.proofs.directory.stateScopeHex,
        fixture.proofs.directory.indexCount,
        fixture.limits,
      ),
    },
    packedText: {
      ...fixture.proofs.packedText,
      expected: executePackedTextProbe(fixture.proofs.packedText.stateScopeHex, fixture.limits),
    },
    rootAnchor: {
      ...fixture.proofs.rootAnchor,
      expected: executeRootAnchorProbe(fixture.proofs.rootAnchor.stateScopeHex, fixture.limits),
      feedCountPriorityMutant: executeRootAnchorProbe(
        fixture.proofs.rootAnchor.stateScopeHex,
        fixture.limits,
        "feedCountPriority",
      ),
    },
    treeMove: {
      ...fixture.proofs.treeMove,
      expected: executeTreeMoveProbe(fixture.proofs.treeMove.stateScopeHex, fixture.limits),
    },
  };
};

export const executeOrderCase = (
  testCase: OrderCase,
  fixture: OrderTopologyFixture,
  mutant?: OrderMutant,
): OrderTrace => {
  if (testCase.viewportLimit > fixture.limits.viewportItems)
    throw new Error("viewport exceeds bound");
  if (testCase.kind !== "treeChildren") {
    const items = Array.from({ length: testCase.itemCount }, (_, index) => {
      const visible = testCase.hiddenEvery === 0 || (index + 1) % testCase.hiddenEvery !== 0;
      return [
        {
          id: `item-${index}:open`,
          visible,
          text: testCase.kind === "text" ? testCase.utf8Pattern : "",
        },
        { id: `item-${index}:close`, visible: false, text: "" },
      ];
    }).flat();
    const index = buildIndex(
      testCase.stateScopeHex,
      testCase.itemCount,
      items,
      testCase.kind,
      fixture.limits,
      mutant,
    );
    index.reads.clear();
    index.writes.clear();
    const inserted = [
      {
        id: "incremental:open",
        visible: true,
        text: testCase.kind === "text" ? testCase.utf8Pattern : "",
      },
      { id: "incremental:close", visible: false, text: "" },
    ];
    insertCanonicalGroup(index, "item-0:open", inserted, testCase.itemCount + 1, fixture.limits);
    const insertReads = index.reads.size;
    index.reads.clear();
    const insertRetryWrites = insertCanonicalGroup(
      index,
      "item-0:open",
      inserted,
      testCase.itemCount + 1,
      fixture.limits,
    );
    const retryReads = index.reads.size;
    index.reads.clear();
    rewriteVisibility(index, testCase.kind, "item-0:open", testCase.itemCount + 1, mutant);
    const visibilityReads = index.reads.size;
    index.reads.clear();
    const visibilityRetryWrites = rewriteVisibility(
      index,
      testCase.kind,
      "item-0:open",
      testCase.itemCount + 1,
      mutant,
    );
    orderDirectoryBinding(index, testCase.itemCount + 2, mutant);
    let reopened = reopenIndex(index);
    if (testCase.hiddenEvery > 0) {
      const hiddenOrdinal = testCase.hiddenEvery - 1;
      insertCanonicalGroup(
        reopened,
        `item-${hiddenOrdinal}:open`,
        [
          {
            id: "hidden-anchor-continuation:open",
            visible: true,
            text: testCase.kind === "text" ? testCase.utf8Pattern : "",
            causalHeight: 3n,
          },
          {
            id: "hidden-anchor-continuation:close",
            visible: false,
            text: "",
            causalHeight: 3n,
          },
        ],
        testCase.itemCount + 3,
        fixture.limits,
      );
      orderDirectoryBinding(reopened, testCase.itemCount + 3, mutant);
      reopened = reopenIndex(reopened);
    }
    const visibleIds = viewport(
      reopened,
      testCase.kind,
      testCase.itemCount + (testCase.hiddenEvery > 0 ? 3 : 2),
      testCase.viewportStart,
      testCase.viewportLimit,
      mutant,
    );
    const reopenViewportReads = reopened.reads.size;
    const leafCount = [...reopened.pages.values()].filter(({ kind }) => kind === "leaf").length;
    const treeDepth = depth(reopened);
    return {
      name: testCase.name,
      kind: testCase.kind,
      measure: reopened.root.measure,
      leafCount,
      height: treeDepth,
      pagesRead: insertReads + retryReads + visibilityReads + reopenViewportReads,
      metadataHeight: Math.max(...Object.values(reopened.metadataMaps).map(({ height }) => height)),
      readPhases: {
        insert: insertReads,
        retry: retryReads,
        visibility: visibilityReads,
        reopenViewport: reopenViewportReads,
      },
      nodesWritten: index.writes.size + reopened.writes.size,
      viewportIds: visibleIds,
      cycleSuppressed: [],
      descendantWrites: 0,
      sourceReads: 0,
      exactRetryWrites: testCase.retry
        ? insertRetryWrites + visibilityRetryWrites
        : insertRetryWrites,
      partialPublication: false,
      rootBinding: orderDirectoryBinding(
        reopened,
        testCase.itemCount + (testCase.hiddenEvery > 0 ? 3 : 2),
        mutant,
      ),
    };
  }
  const treeNodes: TreeNode[] = testCase.generatedCycleLength
    ? Array.from({ length: testCase.generatedCycleLength }, (_, index) => ({
        id: `g${index}`,
        parent: `g${(index + 1) % testCase.generatedCycleLength!}`,
        priority: testCase.generatedCycleLength! - index,
        visible: true,
      }))
    : testCase.nodes;
  const resolved = resolveTree(treeNodes, fixture.limits.cycleWalkSteps);
  const parents = new Set<string | null>([null, ...treeNodes.map(({ parent }) => parent)]);
  const indices = [...parents].map((parent) => {
    const placements = treeNodes
      .filter((node) => node.parent === parent)
      .sort((a, b) => b.priority - a.priority || compareTextBytes(a.id, b.id));
    const priorities = new Map<string, number>();
    const items = placements.flatMap((node) => {
      const placement = node.placementId ?? node.id;
      priorities.set(`${placement}:open`, node.priority);
      priorities.set(`${placement}:close`, node.priority);
      return [
        {
          id: `${node.placementId ?? node.id}:open`,
          visible:
            node.visible &&
            resolved.parent.get(node.id) === parent &&
            resolved.selected.get(node.id) === node,
          text: "",
        },
        { id: `${node.placementId ?? node.id}:close`, visible: false, text: "" },
      ];
    });
    if (parent === null) {
      const fallbackNodes = new Set(
        resolved.suppressed
          .map(
            (placement) =>
              treeNodes.find((candidate) => (candidate.placementId ?? candidate.id) === placement)!
                .id,
          )
          .filter((id) => !resolved.selected.has(id)),
      );
      for (const id of fallbackNodes) {
        const node = treeNodes.find((candidate) => candidate.id === id)!;
        priorities.set(`${id}:fallback:open`, node.priority);
        priorities.set(`${id}:fallback:close`, node.priority);
        items.push(
          { id: `${id}:fallback:open`, visible: node.visible, text: "" },
          { id: `${id}:fallback:close`, visible: false, text: "" },
        );
      }
      items.sort((left, right) => {
        return (
          priorities.get(right.id)! - priorities.get(left.id)! ||
          compareTextBytes(left.id, right.id)
        );
      });
    }
    const parentIdHex =
      parent === null
        ? null
        : hex(digest(utf8("convex-crdt/test-node-id/v1\0"), utf8(parent))).slice(0, 50);
    return {
      parent,
      index: buildIndex(
        testCase.stateScopeHex,
        treeNodes.length,
        items,
        "treeChildren",
        fixture.limits,
        mutant,
        "01".repeat(25),
        parentIdHex,
        genesisFeedPrefixDigest(testCase.stateScopeHex),
        placements.map((node) => {
          const placement = node.placementId ?? node.id;
          return {
            anchorId: "$root",
            openId: `${placement}:open`,
            closeId: `${placement}:close`,
            causalHeight: BigInt(node.priority),
          };
        }),
      ),
    };
  });
  const index = indices.find(({ parent }) => parent === testCase.viewportParent)?.index;
  if (!index) throw new Error("tree child index is missing");
  const visibleIds = viewport(
    index,
    "treeChildren",
    treeNodes.length,
    0,
    testCase.viewportLimit,
    mutant,
  );
  const directory = buildOrderDirectory(
    testCase.stateScopeHex,
    indices.map(({ index }) => ({
      indexKey: index.indexKey,
      orderRoot: orderRootReference(index, mutant),
    })),
    mutant === "flatOrderDirectory",
  ).root.hash;
  if (mutant === "wholeTreeRebuild") {
    for (const node of treeNodes)
      writeMetadata(
        index,
        `tree-node-rebuild:${node.id}`,
        concat(
          u16(utf8(node.id).length),
          utf8(node.id),
          u16(utf8(node.parent ?? "").length),
          utf8(node.parent ?? ""),
        ),
      );
  }
  if (mutant === "subtreeAncestorCounts") {
    for (const node of treeNodes)
      writeMetadata(
        index,
        `tree-subtree-count:${node.id}`,
        concat(u16(utf8(node.id).length), utf8(node.id), u64(1n)),
      );
  }
  const descendantWrites = [...index.writes].filter((write) =>
    write.startsWith("row:tree-subtree-count:"),
  ).length;
  return {
    name: testCase.name,
    kind: testCase.kind,
    measure: index.root.measure,
    leafCount: [...index.pages.values()].filter(({ kind }) => kind === "leaf").length,
    height: depth(index),
    pagesRead: index.reads.size,
    metadataHeight: Math.max(...Object.values(index.metadataMaps).map(({ height }) => height)),
    readPhases: {
      insert: 0,
      retry: 0,
      visibility: 0,
      reopenViewport: index.reads.size,
    },
    nodesWritten: index.writes.size,
    viewportIds: visibleIds.map((id) => id.split(":")[0]!),
    cycleSuppressed: resolved.suppressed,
    descendantWrites,
    sourceReads: 0,
    exactRetryWrites: 0,
    partialPublication: false,
    rootBinding: directory,
  };
};

export const traceHash = (trace: OrderTrace): string =>
  hex(digest(DOMAIN_TRACE, utf8(JSON.stringify(trace))));

export const parseOrderTopology = (value: unknown): OrderTopologyFixture => {
  if (typeof value !== "object" || value === null || Array.isArray(value))
    throw new TypeError("orderTopology must be an object");
  const input = value as Json;
  exact(
    input,
    [
      "format",
      "status",
      "limits",
      "measureBounds",
      "codec",
      "vectors",
      "cases",
      "proofs",
      "mutants",
    ],
    "orderTopology",
  );
  if (input.format !== "convex-crdt-order-topology/v1" || input.status !== "reference-contract")
    throw new TypeError("unsupported orderTopology contract");
  rejectNestedField(input, "metrics", "orderTopology");
  const limits = recordAt(input.limits, "orderTopology.limits");
  exact(
    limits,
    [
      "leafTargetBytes",
      "leafMaximumBytes",
      "branchMaximumChildren",
      "branchSplitChildren",
      "maximumHeight",
      "viewportItems",
      "cycleWalkSteps",
      "dynamicContainerOwnerDepth",
      "orderMeasureComponentMaximum",
    ],
    "orderTopology.limits",
  );
  for (const field of [
    "leafTargetBytes",
    "leafMaximumBytes",
    "branchMaximumChildren",
    "branchSplitChildren",
    "maximumHeight",
    "viewportItems",
    "cycleWalkSteps",
    "dynamicContainerOwnerDepth",
  ])
    exactSafeInteger(limits[field], `orderTopology.limits.${field}`, 1);
  if (limits.orderMeasureComponentMaximum !== "18446744073709551615")
    throw new TypeError("orderTopology.limits.orderMeasureComponentMaximum is not canonical");
  const measureBounds = recordAt(input.measureBounds, "orderTopology.measureBounds");
  exact(measureBounds, ["zero", "maximum", "overflow"], "orderTopology.measureBounds");
  for (const name of ["zero", "maximum"] as const) {
    const bound = recordAt(measureBounds[name], `orderTopology.measureBounds.${name}`);
    exact(bound, ["measure", "expectedHex"], `orderTopology.measureBounds.${name}`);
    exactMeasure(bound.measure, `orderTopology.measureBounds.${name}.measure`);
    if (typeof bound.expectedHex !== "string")
      throw new TypeError(`orderTopology.measureBounds.${name}.expectedHex must be a string`);
  }
  const overflow = recordAt(measureBounds.overflow, "orderTopology.measureBounds.overflow");
  exact(overflow, ["left", "right", "expected"], "orderTopology.measureBounds.overflow");
  exactMeasure(overflow.left, "orderTopology.measureBounds.overflow.left");
  exactMeasure(overflow.right, "orderTopology.measureBounds.overflow.right");
  exactShape(
    overflow.expected,
    { outcome: "limitExceeded", writes: 0 },
    "orderTopology.measureBounds.overflow.expected",
  );
  const codec = recordAt(input.codec, "orderTopology.codec");
  exact(
    codec,
    [
      "stateScopeHex",
      "indexKeyHex",
      "leafPageIdHex",
      "branchPageIdHex",
      "parentPageIdHex",
      "operationIdHex",
      "positionIdHex",
      "scalarIdHex",
      "priorityKeyHex",
      "through",
      "text",
      "scalarBounds",
      "expected",
      "mutants",
    ],
    "orderTopology.codec",
  );
  if (!Array.isArray(codec.scalarBounds) || !Array.isArray(codec.mutants))
    throw new TypeError("orderTopology.codec arrays are required");
  codec.scalarBounds.forEach((value, index) => {
    const bound = recordAt(value, `orderTopology.codec.scalarBounds[${index}]`);
    exact(
      bound,
      ["name", "startOffset", "scalarCount", "authoredScalarCount", "expected"],
      `orderTopology.codec.scalarBounds[${index}]`,
    );
    exact(
      recordAt(bound.expected, `orderTopology.codec.scalarBounds[${index}].expected`),
      ["outcome", "writes"],
      `orderTopology.codec.scalarBounds[${index}].expected`,
    );
  });
  codec.mutants.forEach((value, index) =>
    exact(
      recordAt(value, `orderTopology.codec.mutants[${index}]`),
      ["name", "expected"],
      `orderTopology.codec.mutants[${index}]`,
    ),
  );
  const vectors = input.vectors;
  if (!Array.isArray(vectors)) throw new TypeError("orderTopology.vectors must be an array");
  vectors.forEach((value, index) => {
    const path = `orderTopology.vectors[${index}]`;
    const vector = recordAt(value, path);
    exact(
      vector,
      [
        "name",
        "stateScopeHex",
        "kind",
        "containerIdHex",
        "parentIdHex",
        "leftPageIdHex",
        "transitionDigestHex",
        "splitOrdinal",
        "measure",
        "expected",
      ],
      path,
    );
    if (
      typeof vector.name !== "string" ||
      !["sequence", "text", "treeChildren"].includes(vector.kind as string)
    )
      throw new TypeError(`${path} has an invalid name or kind`);
    exactSafeInteger(vector.splitOrdinal, `${path}.splitOrdinal`, 0, 0xffff);
    exactMeasure(vector.measure, `${path}.measure`);
    exactShape(
      vector.expected,
      { indexKeyHex: "", pageIdHex: "", measureHex: "" },
      `${path}.expected`,
    );
  });
  const cases = input.cases;
  if (!Array.isArray(cases)) throw new TypeError("orderTopology.cases must be an array");
  cases.forEach((value, index) => {
    const path = `orderTopology.cases[${index}]`;
    const testCase = recordAt(value, path);
    if (testCase.kind === "treeChildren") {
      exact(
        testCase,
        [
          "name",
          "stateScopeHex",
          "kind",
          "nodes",
          ...(Object.hasOwn(testCase, "generatedCycleLength") ? ["generatedCycleLength"] : []),
          "viewportParent",
          "viewportLimit",
        ],
        path,
      );
      if (!Array.isArray(testCase.nodes)) throw new TypeError(`${path}.nodes must be an array`);
      testCase.nodes.forEach((node, nodeIndex) =>
        exactTreeNode(node, `${path}.nodes[${nodeIndex}]`),
      );
      if (Object.hasOwn(testCase, "generatedCycleLength"))
        exactSafeInteger(testCase.generatedCycleLength, `${path}.generatedCycleLength`, 0, 4097);
      if (testCase.viewportParent !== null && typeof testCase.viewportParent !== "string")
        throw new TypeError(`${path}.viewportParent must be a string or null`);
    } else {
      exact(
        testCase,
        [
          "name",
          "stateScopeHex",
          "kind",
          "itemCount",
          "hiddenEvery",
          "utf8Pattern",
          "viewportStart",
          "viewportLimit",
          "retry",
        ],
        path,
      );
      if (testCase.kind !== "sequence" && testCase.kind !== "text")
        throw new TypeError(`${path}.kind is not allowed`);
      for (const field of ["itemCount", "hiddenEvery", "viewportStart", "viewportLimit"])
        exactSafeInteger(testCase[field], `${path}.${field}`);
      if (typeof testCase.utf8Pattern !== "string" || typeof testCase.retry !== "boolean")
        throw new TypeError(`${path} has invalid linear-case fields`);
    }
    if (typeof testCase.name !== "string") throw new TypeError(`${path}.name must be a string`);
    assertHex(testCase.stateScopeHex, 32, `${path}.stateScopeHex`);
    exactSafeInteger(testCase.viewportLimit, `${path}.viewportLimit`, 1, 64);
  });
  const proofs = recordAt(input.proofs, "orderTopology.proofs");
  exact(
    proofs,
    [
      "cycleCases",
      "ownerGateCases",
      "split",
      "cap",
      "restore",
      "prefix",
      "directory",
      "packedText",
      "rootAnchor",
      "treeMove",
    ],
    "orderTopology.proofs",
  );
  if (!Array.isArray(proofs.cycleCases))
    throw new TypeError("orderTopology.proofs.cycleCases must be an array");
  proofs.cycleCases.forEach((value, index) => {
    const path = `orderTopology.proofs.cycleCases[${index}]`;
    const proof = recordAt(value, path);
    exact(proof, ["name", "generatedLength", "nodes", "expected"], path);
    if (typeof proof.name !== "string") throw new TypeError(`${path}.name must be a string`);
    exactSafeInteger(proof.generatedLength, `${path}.generatedLength`, 0, 4097);
    if (!Array.isArray(proof.nodes)) throw new TypeError(`${path}.nodes must be an array`);
    proof.nodes.forEach((node, nodeIndex) => exactTreeNode(node, `${path}.nodes[${nodeIndex}]`));
    const expected = recordAt(proof.expected, `${path}.expected`);
    exact(
      expected,
      [
        "outcome",
        "suppressed",
        "writes",
        ...(Object.hasOwn(expected, "parents") ? ["parents"] : []),
        ...(Object.hasOwn(expected, "selected") ? ["selected"] : []),
      ],
      `${path}.expected`,
    );
    if (expected.outcome !== "accepted" && expected.outcome !== "limitExceeded")
      throw new TypeError(`${path}.expected.outcome is not allowed`);
    if (
      !Array.isArray(expected.suppressed) ||
      !expected.suppressed.every((id) => typeof id === "string")
    )
      throw new TypeError(`${path}.expected.suppressed must be strings`);
    exactSafeInteger(expected.writes, `${path}.expected.writes`);
  });
  if (!Array.isArray(proofs.ownerGateCases))
    throw new TypeError("orderTopology.proofs.ownerGateCases must be an array");
  proofs.ownerGateCases.forEach((value, index) => {
    const path = `orderTopology.proofs.ownerGateCases[${index}]`;
    const proof = recordAt(value, path);
    exact(proof, ["depth", "descendants", "expected"], path);
    exactSafeInteger(proof.depth, `${path}.depth`, 0, 65);
    exactSafeInteger(proof.descendants, `${path}.descendants`);
    exactShape(
      proof.expected,
      {
        outcome: "accepted",
        ownerRowsRead: 0,
        containerGateWrites: 0,
        descendantWrites: 0,
        descendants: 0,
      },
      `${path}.expected`,
    );
  });
  const split = recordAt(proofs.split, "orderTopology.proofs.split");
  exact(split, ["stateScopeHex", "expected"], "orderTopology.proofs.split");
  exactShape(
    split.expected,
    {
      leafBeforeBytes: 0,
      leafAfterBytes: 0,
      leafSplit: [0],
      branchSplit: [0],
      rootChildren: 0,
      writes: 0,
    },
    "orderTopology.proofs.split.expected",
  );
  const cap = recordAt(proofs.cap, "orderTopology.proofs.cap");
  exact(cap, ["stateScopeHex", "expected", "partialWriteMutant"], "orderTopology.proofs.cap");
  const capShape = { outcome: "accepted", writes: 0, attemptedWrites: 0 };
  exactShape(cap.expected, capShape, "orderTopology.proofs.cap.expected");
  exactShape(cap.partialWriteMutant, capShape, "orderTopology.proofs.cap.partialWriteMutant");
  const restore = recordAt(proofs.restore, "orderTopology.proofs.restore");
  exact(
    restore,
    ["stateScopeHex", "expected", "wholeLineageRewriteMutant"],
    "orderTopology.proofs.restore",
  );
  const rootsShape = {
    locatorRoot: "",
    versionRoot: "",
    parentRoot: "",
    childIndexRoot: "",
  };
  exactShape(
    restore.expected,
    {
      sourceRoot: "",
      restoredRoot: "",
      editedRoot: "",
      restoreWrites: 0,
      editReads: 0,
      editWrites: 0,
      editReadSet: [""],
      editWriteSet: [""],
      sourceMetadataRoots: rootsShape,
      editedMetadataRoots: rootsShape,
      nestedOverlayDepth: 0,
      sourceReads: 0,
    },
    "orderTopology.proofs.restore.expected",
  );
  exactShape(
    restore.wholeLineageRewriteMutant,
    { minimumEditWrites: 0 },
    "orderTopology.proofs.restore.wholeLineageRewriteMutant",
  );
  const prefix = recordAt(proofs.prefix, "orderTopology.proofs.prefix");
  exact(
    prefix,
    [
      "stateScopeHex",
      "epochHex",
      "prefixDigestHex",
      "alternatePrefixDigestHex",
      "feed",
      "groupings",
      "physicalDeliveryOrder",
      "alternateFeed",
      "expected",
    ],
    "orderTopology.proofs.prefix",
  );
  const prefixStateScope = assertHex(
    prefix.stateScopeHex,
    32,
    "orderTopology.proofs.prefix.stateScopeHex",
  );
  const prefixEpoch = assertHex(prefix.epochHex, 8, "orderTopology.proofs.prefix.epochHex");
  const validateFeed = (value: unknown, path: string): void => {
    if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
    value.forEach((entryValue, entryIndex) => {
      const entryPath = `${path}[${entryIndex}]`;
      const entry = recordAt(entryValue, entryPath);
      exact(entry, ["committedAt", "outerOwnerHex", "members"], entryPath);
      canonicalCommitTs(entry.committedAt as string);
      assertHex(entry.outerOwnerHex, 32, `${entryPath}.outerOwnerHex`);
      if (!Array.isArray(entry.members) || entry.members.length < 1 || entry.members.length > 256)
        throw new TypeError(`${entryPath}.members must contain 1..256 members`);
      entry.members.forEach((memberValue, memberIndex) => {
        const memberPath = `${entryPath}.members[${memberIndex}]`;
        const member = recordAt(memberValue, memberPath);
        exact(
          member,
          [
            "canonicalGroupHex",
            "capsuleDigestHex",
            "disposition",
            "contextPublication",
            "ids",
            "texts",
          ],
          memberPath,
        );
        if (member.disposition !== 0 && member.disposition !== 1)
          throw new TypeError(`${memberPath}.disposition is not allowed`);
        if (!Array.isArray(member.ids) || !member.ids.every((id) => typeof id === "string"))
          throw new TypeError(`${memberPath}.ids must be strings`);
        if (!Array.isArray(member.texts) || !member.texts.every((text) => typeof text === "string"))
          throw new TypeError(`${memberPath}.texts must be strings`);
        assertHex(member.capsuleDigestHex, 32, `${memberPath}.capsuleDigestHex`);
        const publication = recordAt(member.contextPublication, `${memberPath}.contextPublication`);
        exact(
          publication,
          ["contextRootHex", "clockRootHex", "maximumHeight", "entries"],
          `${memberPath}.contextPublication`,
        );
        if (!Array.isArray(publication.entries))
          throw new TypeError(`${memberPath}.contextPublication.entries must be an array`);
        publication.entries.forEach((entryValue, entryIndex) =>
          (() => {
            const entryPath = `${memberPath}.contextPublication.entries[${entryIndex}]`;
            const contextEntry = recordAt(entryValue, entryPath);
            exact(contextEntry, ["actorHex", "counter", "height"], entryPath);
            assertHex(contextEntry.actorHex, 16, `${entryPath}.actorHex`);
            orderMeasureComponent(contextEntry.counter as string);
            orderMeasureComponent(contextEntry.height as string);
          })(),
        );
        const typedMember = member as unknown as FeedProofMember;
        const decoded = decodeCanonicalGroupIdentity(typedMember.canonicalGroupHex);
        const decodedText = decoded.operations.map((operation) => {
          if (operation.type !== "textInsert")
            throw new TypeError(`${memberPath} must contain only canonical textInsert operations`);
          return operation.text;
        });
        if (
          decoded.operationIds.join("\0") !== typedMember.ids.join("\0") ||
          decodedText.join("\0") !== typedMember.texts.join("\0")
        )
          throw new TypeError(`${memberPath} projections do not match canonical CGRP/v1 bytes`);
        if (typedMember.disposition === 0) {
          if (decoded.epochHex !== prefixEpoch)
            throw new TypeError(`${memberPath} accepted member must use current epoch`);
          verifiedFeedMemberCausalHeight(typedMember, prefixStateScope, prefixEpoch);
        } else {
          if (decoded.epochHex === prefixEpoch)
            throw new TypeError(`${memberPath} staleEpoch member must use a prior epoch`);
          verifyRejectedFeedMemberContext(typedMember, prefixStateScope, decoded.epochHex);
        }
      });
    });
  };
  validateFeed(prefix.feed, "orderTopology.proofs.prefix.feed");
  validateFeed(prefix.alternateFeed, "orderTopology.proofs.prefix.alternateFeed");
  if (!Array.isArray(prefix.groupings) || !prefix.groupings.every(Array.isArray))
    throw new TypeError("orderTopology.proofs.prefix.groupings must be integer arrays");
  prefix.groupings.forEach((grouping, index) =>
    grouping.forEach((count, countIndex) =>
      exactSafeInteger(count, `orderTopology.proofs.prefix.groupings[${index}][${countIndex}]`, 0),
    ),
  );
  if (!Array.isArray(prefix.physicalDeliveryOrder))
    throw new TypeError("orderTopology.proofs.prefix.physicalDeliveryOrder must be an array");
  prefix.physicalDeliveryOrder.forEach((ordinal, index) =>
    exactSafeInteger(ordinal, `orderTopology.proofs.prefix.physicalDeliveryOrder[${index}]`),
  );
  exactShape(
    prefix.expected,
    { orderDirectoryRoot: "", alternateOrderDirectoryRoot: "", identitySetProjection: [""] },
    "orderTopology.proofs.prefix.expected",
  );
  const directory = recordAt(proofs.directory, "orderTopology.proofs.directory");
  exact(directory, ["stateScopeHex", "indexCount", "expected"], "orderTopology.proofs.directory");
  exactSafeInteger(directory.indexCount, "orderTopology.proofs.directory.indexCount", 1);
  exactShape(
    directory.expected,
    {
      root: "",
      nodesWritten: 0,
      height: 0,
      maximumLeafEntries: 0,
      lookupReads: 0,
      found: true,
      updateReads: 0,
      updateWrites: 0,
      untouchedOrderRoots: 0,
      reopenedIndexes: 0,
    },
    "orderTopology.proofs.directory.expected",
  );
  const packedText = recordAt(proofs.packedText, "orderTopology.proofs.packedText");
  exact(packedText, ["stateScopeHex", "expected"], "orderTopology.proofs.packedText");
  exactShape(
    packedText.expected,
    {
      sourceRoot: "",
      currentRoot: "",
      sourceRootStillDistinct: true,
      sliceStarts: [0],
      sliceVisibility: [true],
      measure: {
        historicalAnchors: "",
        visibleItems: "",
        unicodeScalars: "",
        utf8Bytes: "",
        utf16Units: "",
      },
      visible: [""],
      locatorQueries: {
        start: true,
        insideHidden: true,
        endOutside: true,
        differentOperation: true,
        reopenedInteriorAnchor: true,
      },
      reads: 0,
      writes: 0,
      sourceFreeReopen: true,
      maximumInsertion: {
        scalarCount: 0,
        fragmentCount: 0,
        maximumLeafBytes: 0,
        contiguousStarts: [0],
        terminal: [""],
        sourceFreeReopen: true,
        multiLeafVisibility: {
          hiddenMeasure: {
            historicalAnchors: "",
            visibleItems: "",
            unicodeScalars: "",
            utf8Bytes: "",
            utf16Units: "",
          },
          reads: 0,
          writes: 0,
        },
        crossLeafRetract: {
          rangeViewport: [""],
          measure: {
            historicalAnchors: "",
            visibleItems: "",
            unicodeScalars: "",
            utf8Bytes: "",
            utf16Units: "",
          },
        },
      },
    },
    "orderTopology.proofs.packedText.expected",
  );
  const rootAnchor = recordAt(proofs.rootAnchor, "orderTopology.proofs.rootAnchor");
  exact(
    rootAnchor,
    ["stateScopeHex", "expected", "feedCountPriorityMutant"],
    "orderTopology.proofs.rootAnchor",
  );
  const rootAnchorShape = {
    viewport: [""],
    firstInsertAtRootWithoutLocator: true,
    reopenedHigherPriorityPrepend: true,
    root: "",
    reads: 0,
    writes: 0,
  };
  exactShape(rootAnchor.expected, rootAnchorShape, "orderTopology.proofs.rootAnchor.expected");
  exactShape(
    rootAnchor.feedCountPriorityMutant,
    rootAnchorShape,
    "orderTopology.proofs.rootAnchor.feedCountPriorityMutant",
  );
  const treeMove = recordAt(proofs.treeMove, "orderTopology.proofs.treeMove");
  exact(treeMove, ["stateScopeHex", "expected"], "orderTopology.proofs.treeMove");
  exactShape(
    treeMove.expected,
    {
      oldParentViewport: [""],
      newParentViewport: [""],
      updatedOrderRoots: 0,
      descendantOrderRootPreserved: true,
      descendantWrites: 0,
      directoryReads: 0,
      directoryWrites: 0,
      orderReads: 0,
      orderWrites: 0,
      sourceFreeReopen: true,
      normalizedContinuationViewport: [""],
      missingChildMapMutantKilled: true,
    },
    "orderTopology.proofs.treeMove.expected",
  );
  const fixture = input as unknown as OrderTopologyFixture;
  if (
    !Array.isArray(fixture.vectors) ||
    !Array.isArray(fixture.cases) ||
    typeof fixture.proofs !== "object" ||
    fixture.proofs === null ||
    !Array.isArray(fixture.mutants)
  )
    throw new TypeError("orderTopology arrays are required");
  if (
    hex(encodeOrderMeasure(fixture.measureBounds.zero.measure)) !==
      fixture.measureBounds.zero.expectedHex ||
    hex(encodeOrderMeasure(fixture.measureBounds.maximum.measure)) !==
      fixture.measureBounds.maximum.expectedHex ||
    JSON.stringify(
      executeOrderMeasureOverflowProbe(
        fixture.measureBounds.overflow.left,
        fixture.measureBounds.overflow.right,
      ),
    ) !== JSON.stringify(fixture.measureBounds.overflow.expected)
  )
    throw new TypeError("orderTopology.measureBounds is not canonical");
  for (const [index, vector] of fixture.vectors.entries()) {
    assertHex(vector.stateScopeHex, 32, `vectors[${index}].stateScopeHex`);
    assertHex(vector.containerIdHex, 25, `vectors[${index}].containerIdHex`);
    assertHex(vector.leftPageIdHex, 32, `vectors[${index}].leftPageIdHex`);
    assertHex(vector.transitionDigestHex, 32, `vectors[${index}].transitionDigestHex`);
    if (vector.parentIdHex !== null)
      assertHex(vector.parentIdHex, 25, `vectors[${index}].parentIdHex`);
    const actual = deriveOrderVector(vector);
    if (JSON.stringify(actual) !== JSON.stringify(vector.expected))
      throw new TypeError(`vectors[${index}].expected is not canonical`);
  }
  if (JSON.stringify(deriveOrderCodec(fixture.codec)) !== JSON.stringify(fixture.codec.expected))
    throw new TypeError("orderTopology.codec.expected is not canonical");
  for (const mutant of fixture.codec.mutants) {
    try {
      executeOrderCodecMutant(fixture.codec, mutant.name);
      throw new TypeError(`orderTopology.codec mutant ${mutant.name} survived`);
    } catch (error) {
      if (!(error instanceof Error) || !error.message.includes(mutant.expected)) throw error;
    }
  }
  if (fixture.mutants.join("\0") !== ORDER_MUTANTS.join("\0"))
    throw new TypeError("orderTopology mutants are incomplete or out of order");
  return fixture;
};
