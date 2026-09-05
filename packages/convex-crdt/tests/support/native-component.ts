// Strict, independent logical subject for the component-native hosted fixture.
// It models commit ordering and OCC read/write sets; it is not a Convex emulator.
import { createHash } from "node:crypto";

import { getDocumentSize, type Value } from "convex/values";

const compareUtf8 = (left: string, right: string): number =>
  Buffer.compare(Buffer.from(left, "utf8"), Buffer.from(right, "utf8"));

import {
  createNativeStore,
  createNativeStoreMutant,
  NativeStoreInvariantError,
} from "./native-store.js";
import type {
  AccessMeters,
  FeedPrefix as StoreFeedPrefix,
  FeedRecord,
  NativeStoreData,
  NativeStoreMutant,
  NativeStoreRead,
  NativeStoreReadResult,
  StoreAccess,
} from "./native-store.js";

export const NODE_FAMILIES = [
  "clock",
  "state",
  "directory",
  "settlement",
  "visibility",
  "capsule",
  "container",
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
  "value",
] as const;
export type NodeFamily = (typeof NODE_FAMILIES)[number];

export const TERMINAL_DISPOSITIONS = [
  "applied",
  "identityConflict",
  "staleEpoch",
  "limitExceeded",
  "dependencyCycle",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
] as const;
export type TerminalDisposition = (typeof TERMINAL_DISPOSITIONS)[number];
type Disposition = TerminalDisposition | "duplicate";
export const TERMINAL_DISPOSITION_TAG: Readonly<Record<TerminalDisposition, number>> = {
  applied: 0,
  identityConflict: 1,
  staleEpoch: 2,
  limitExceeded: 3,
  dependencyCycle: 4,
  dependencyRejected: 5,
  dependencyExcluded: 6,
  invalidGroup: 7,
  bundleRejected: 8,
};
export const DURABLE_SETTLEMENT_DISPOSITIONS = [
  "applied",
  "staleEpoch",
  "limitExceeded",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
] as const;
export type DurableSettlementDisposition = (typeof DURABLE_SETTLEMENT_DISPOSITIONS)[number];
export const DURABLE_SETTLEMENT_TAG: Readonly<Record<DurableSettlementDisposition, number>> = {
  applied: 0,
  staleEpoch: 1,
  limitExceeded: 2,
  dependencyRejected: 3,
  dependencyExcluded: 4,
  invalidGroup: 5,
  bundleRejected: 6,
};
type Effect = "value" | "none";
type ReceiptTamper =
  | "none"
  | "skipFirst"
  | "reorder"
  | "count"
  | "digest"
  | "capsule"
  | "dropCapsule";

export type FeedMember = {
  id: string;
  disposition: Disposition;
  effect: Effect;
};

export type FeedOperation =
  | {
      type: "beginAdmission";
      tx: string;
      replica: string;
      actor: string;
      bundle: string;
      members: FeedMember[];
    }
  | { type: "commitAdmission"; tx: string }
  | { type: "abortAdmission"; tx: string }
  | { type: "pull"; replica: string; limit: number; page: string }
  | { type: "receipt"; replica: string; page: string; tamper: ReceiptTamper }
  | { type: "dropPage"; page: string }
  | { type: "reopen"; replica: string }
  | { type: "checkpoint"; replica: string; checkpoint: string }
  | { type: "resumeFromContext"; replica: string; group: string }
  | { type: "hostedRead"; bound: number; read: string };

export type NodeOperation =
  | { type: "beginPush"; tx: string; exactRetry: boolean; checkpointSuperseded: boolean }
  | {
      type: "createNode";
      tx: string;
      id: string;
      family: NodeFamily;
      codec: number;
      bytesHex: string;
    }
  | { type: "readNode"; tx: string; id: string }
  | { type: "commitPush"; tx: string }
  | { type: "publishRoot"; root: string; node: string; hint: string | null }
  | { type: "readRoot"; root: string }
  | { type: "corruptPhysical"; id: string; bytesHex: string };

export type FeedCase = {
  name: string;
  lineage: string;
  fieldLineage: FieldLineage;
  epoch: string;
  operations: FeedOperation[];
  expected: { traceHash: string };
};

export type NodeMutant = "uniqueIndex" | "scanPastCorrupt" | "deleteLast" | "doubleDelete";

type NodeAccess = {
  kind: "point" | "range";
  purpose: "physicalHint" | "completeNodeRef";
  index: "by_id" | "by_family_codec_length_hash";
  unique: boolean;
  take: number;
  returnedIds: string[];
  documentsRead: number;
};

type NodeMeters = {
  pointLookups: number;
  indexedRangeLookups: number;
  documentsRead: number;
  nodesWritten: number;
  nodesDeleted: number;
  checkpointsDeleted: number;
};

export type NodeAcceptanceTrace = {
  operations: LogicalTrace[];
  accesses: NodeAccess[];
  meters: NodeMeters;
  finalNodes: string[];
};

export type NodeCase = {
  name: string;
  operations: NodeOperation[];
  expected: NodeAcceptanceTrace & { traceHex: string; traceHash: string };
  mutants: { mode: NodeMutant; traceHash: string }[];
};

export const LAYOUT_ROW_KINDS = ["stateNode", "directoryNode", "textNode", "valueNode"] as const;
export type LayoutRowKind = (typeof LAYOUT_ROW_KINDS)[number];

export const LAYOUT_MUTANTS = [
  "ignoreConvexRowOverhead",
  "scalarPerRowText",
  "oneMiBHotTarget",
] as const;
export type LayoutMutant = (typeof LAYOUT_MUTANTS)[number];

type NodeRowTemplate = {
  kind: LayoutRowKind;
  family: NodeFamily;
  codec: number;
  rootHashHex: string;
};

export type LayoutRowTemplate = NodeRowTemplate;

export type LayoutMeasurement = {
  rowKind: LayoutRowKind;
  targetBytes: number;
  effectivePayloadBytes: number;
  rowsPerLeaf: number;
  rowBytes: number;
  leafBytes: number;
  rowOverheadBytes: number;
  copyLeaves: number;
  copyDocuments: number;
  copyBytes: number;
  documentLimitBytes: number;
  writeBudgetBytes: number;
  documentStatus: "fits" | "exceeds";
  writeStatus: "candidateRange" | "consumesBudget" | "exceedsBudget";
};

export type LayoutAcceptanceTrace = { measurements: LayoutMeasurement[] };

export type LayoutMeasurements = {
  oracle: "convex@1.45.0/getDocumentSize";
  status: "measurement-only-no-semantic-page-codec-credit";
  copyLeaves: number;
  documentLimitBytes: number;
  writeBudgetBytes: number;
  targets: number[];
  rows: LayoutRowTemplate[];
  expected: LayoutAcceptanceTrace & { traceHex: string; traceHash: string };
  mutants: { mode: LayoutMutant; traceHash: string }[];
};

export type NativeComponentFixture = {
  format: "convex-crdt-native-component/v1";
  status: "reference-contract";
  proof: "test-only-not-real-convex";
  limits: { receiptEntries: number };
  vectors: {
    genesis: FeedPrefix;
    feedEntries: FeedEntryVector[];
    nodeContent: NodeContentVector[];
    nodeRefEncoding: NodeRefEncodingVector[];
    integerBounds: { commitTs: string; entryCount: string };
  };
  feedCases: FeedCase[];
  nodeCases: NodeCase[];
  storeCases: StoreCase[];
  commitTsWitness: unknown;
  receiptProof: unknown;
  occCases: unknown;
  fullFoldBase: unknown;
  pageCodec: unknown;
  orderTopology: unknown;
  textMarkIndex: unknown;
  valueAndFamilyCodec: unknown;
  schema: unknown;
  layoutMeasurements: LayoutMeasurements;
};

type StorePrefixWire = {
  throughCommitTs: string | null;
  entryCount: string;
  prefixDigest: string;
  contextRoot: string;
  stateRoot: string;
  pageDirectoryRoot: string;
  orderDirectoryRoot: string;
};

type StoreFeedWire = {
  id: string;
  lineage: string;
  epoch: string;
  committedAt: string;
  entryDigest: string;
};

type StoreBaseWire = {
  source: "genesis" | "checkpoint" | "confirmedReplica";
  rowId: string | null;
  prefix: StorePrefixWire;
};

type StoreResultWire =
  | {
      status: "current";
      upperCommitTs: string | null;
      base: StoreBaseWire;
      materialized: { base: StorePrefixWire; suffix: StoreFeedWire[] };
    }
  | { status: "catchUp"; upperCommitTs: string; base: StoreBaseWire }
  | { status: "invariantError"; message: string };

type StoreScopeWire = { lineage: string | null; epoch: string | null };
type StoreAccessWire =
  | {
      kind: "range";
      purpose: "latestFeed" | "checkpointBase" | "confirmedReplicaBase" | "suffix";
      table: "checkpoints" | "confirmedReplicas" | "feedEntries";
      index:
        | "by_lineage_epoch_through"
        | "by_lineage_epoch_confirmed_through"
        | "by_lineage_epoch_committed_at";
      scope: StoreScopeWire;
      lowerExclusive: string | null;
      upperInclusive: string | null;
      order: "asc" | "desc";
      take: number;
      returnedIds: string[];
      documentsRead: number;
      bytesRead: number;
    }
  | {
      kind: "point";
      table: "fieldHeads";
      key: string;
      result: "hit" | "miss";
      returnedIds: string[];
      documentsRead: number;
      bytesRead: number;
    };

export type StoreTraceWire = {
  result: StoreResultWire;
  accesses: StoreAccessWire[];
  meters: AccessMeters;
};

export type StoreCase = {
  name: string;
  initialRows: NativeStoreData;
  request: NativeStoreRead;
  expected: StoreTraceWire & { traceHex: string; traceHash: string };
  mutants: { mode: NativeStoreMutant; traceHash: string }[];
};

export type NodeRef = {
  family: NodeFamily;
  codec: number;
  canonicalLength: number;
  rootHash: string;
};

export type FieldLineage =
  | { kind: "final"; table: string; hostedRowId: string; field: string }
  | { kind: "provisional"; digestHex: string };

export type CanonicalFeedMember = {
  groupIdHex: string;
  disposition: DurableSettlementDisposition;
  capsuleDigestHex: string;
};

export type FeedEntryVector = {
  name: string;
  lineage: FieldLineage;
  epoch: string;
  committedAt: string;
  outerOwnerHex: string;
  members: CanonicalFeedMember[];
  expected: {
    scopeHex: string;
    entryHex: string;
    entryDigest: string;
    d0: string;
    d1: string;
  };
};

export type NodeContentVector = {
  name: string;
  family: NodeFamily;
  codec: number;
  bytesHex: string;
  expected: NodeRef & { refHex: string };
};

export type NodeRefEncodingVector = {
  name: string;
  ref: NodeRef;
  expectedHex: string;
};

export type FeedPrefix = {
  lineage: FieldLineage;
  epoch: string;
  throughCommitTs: string | null;
  entryCount: string;
  prefixDigest: string;
  contextRoot: string;
  stateRoot: NodeRef;
  pageDirectoryRoot: NodeRef;
  orderDirectoryRoot: NodeRef;
};

export type LogicalTrace = {
  operation: string;
  outcome: string;
  reads: string[];
  writes: string[];
  facts: Record<string, unknown>;
};

const hash = (...parts: string[]): string => {
  const digest = createHash("sha256");
  for (const part of parts) digest.update(part);
  return digest.digest("hex");
};

const hashBytes = (...parts: Uint8Array[]): string => {
  const digest = createHash("sha256");
  for (const part of parts) digest.update(part);
  return digest.digest("hex");
};

const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value);
const u16 = (value: number): Uint8Array => {
  const output = new Uint8Array(2);
  new DataView(output.buffer).setUint16(0, value);
  return output;
};
const u32 = (value: number): Uint8Array => {
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value);
  return output;
};
const u64 = (value: bigint): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, value);
  return output;
};
const i64 = (value: bigint): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigInt64(0, value);
  return output;
};
const rawHex = (value: string): Uint8Array => Uint8Array.from(Buffer.from(value, "hex"));

const lineageKeyBytes = (lineage: FieldLineage): Uint8Array => {
  const body =
    lineage.kind === "final"
      ? new Uint8Array([
          ...u32(utf8(lineage.table).length),
          ...utf8(lineage.table),
          ...u32(utf8(lineage.hostedRowId).length),
          ...utf8(lineage.hostedRowId),
          ...u32(utf8(lineage.field).length),
          ...utf8(lineage.field),
        ])
      : rawHex(lineage.digestHex);
  return rawHex(
    hashBytes(
      utf8("convex-crdt/field-lineage-key/v1\0"),
      Uint8Array.of(lineage.kind === "final" ? 0 : 1),
      u32(body.length),
      body,
    ),
  );
};

const scopeBytes = (lineage: FieldLineage, epoch: string | number | bigint): Uint8Array => {
  const lineageBytes = lineageKeyBytes(lineage);
  const output = new Uint8Array(40);
  output.set(lineageBytes, 0);
  output.set(u64(BigInt(epoch)), 32);
  return output;
};

const labelRaw = (domain: string, label: string, length: number): Uint8Array =>
  rawHex(hashBytes(utf8(domain), utf8(label))).slice(0, length);

const canonicalIds = (ids: ReadonlySet<string>): string => [...ids].sort(compareUtf8).join("\0");
const contextRoot = (lineage: FieldLineage, epoch: string, ids: ReadonlySet<string>): string => {
  if (ids.size === 0) {
    const emptyRoot = rawHex(hashBytes(Uint8Array.of(0x02, 0x00)));
    return `cc1_${hashBytes(
      Uint8Array.of(0x03),
      utf8("convex-crdt-context/v1"),
      scopeBytes(lineage, epoch),
      emptyRoot,
      u64(0n),
    )}`;
  }
  return `cc1_${hashBytes(
    utf8("convex-crdt-test/context-set/v1\0"),
    scopeBytes(lineage, epoch),
    utf8(canonicalIds(ids)),
  )}`;
};

const deriveNodeRefBytes = (
  family: NodeFamily,
  codec: number,
  canonicalBytes: Uint8Array,
): NodeRef => ({
  family,
  codec,
  canonicalLength: canonicalBytes.length,
  rootHash: hashBytes(
    utf8("convex-crdt/node-content/v1\0"),
    Uint8Array.of(NODE_FAMILIES.indexOf(family)),
    u16(codec),
    u32(canonicalBytes.length),
    canonicalBytes,
  ),
});

export const deriveNodeRef = (family: NodeFamily, codec: number, bytesHex: string): NodeRef =>
  deriveNodeRefBytes(family, codec, rawHex(bytesHex));

export const encodeNodeRef = (ref: NodeRef): string =>
  Buffer.from(
    new Uint8Array([
      NODE_FAMILIES.indexOf(ref.family),
      ...u16(ref.codec),
      ...u32(ref.canonicalLength),
      ...rawHex(ref.rootHash),
    ]),
  ).toString("hex");

export const deriveFeedEntryVector = (
  vector: Omit<FeedEntryVector, "expected">,
): FeedEntryVector["expected"] => {
  const scope = scopeBytes(vector.lineage, BigInt(vector.epoch));
  const entry = new Uint8Array([
    ...utf8("convex-crdt/feed-entry/v1\0"),
    ...scope,
    ...i64(BigInt(vector.committedAt)),
    ...rawHex(vector.outerOwnerHex),
    ...u16(vector.members.length),
    ...vector.members.flatMap((member) => [
      ...rawHex(member.groupIdHex),
      DURABLE_SETTLEMENT_TAG[member.disposition],
      ...rawHex(member.capsuleDigestHex),
    ]),
  ]);
  const d0 = hashBytes(utf8("convex-crdt/feed-prefix/genesis/v1\0"), scope);
  const entryDigest = hashBytes(entry);
  return {
    scopeHex: Buffer.from(scope).toString("hex"),
    entryHex: Buffer.from(entry).toString("hex"),
    entryDigest,
    d0,
    d1: hashBytes(utf8("convex-crdt/feed-prefix/step/v1\0"), rawHex(d0), rawHex(entryDigest)),
  };
};

const stateRef = (
  lineage: FieldLineage,
  _epoch: string,
  ids: ReadonlySet<string>,
  family: "state" | "directory",
): NodeRef => {
  const canonical =
    ids.size === 0
      ? new Uint8Array([
          ...utf8(
            family === "state"
              ? "convex-crdt/normalized-state-empty/v1\0"
              : "convex-crdt/page-directory-empty/v1\0",
          ),
          ...lineageKeyBytes(lineage),
        ])
      : new Uint8Array([
          ...utf8(
            family === "state"
              ? "convex-crdt-test/normalized-state/v1\0"
              : "convex-crdt-test/page-directory/v1\0",
          ),
          ...lineageKeyBytes(lineage),
          ...utf8(canonicalIds(ids)),
        ]);
  return deriveNodeRefBytes(family, 1, canonical);
};

const orderDirectoryRef = (
  lineage: FieldLineage,
  _epoch: string,
  ids: ReadonlySet<string>,
): NodeRef => {
  const canonical = new Uint8Array([
    ...utf8(
      ids.size === 0
        ? "convex-crdt/order-directory-empty/v1\0"
        : "convex-crdt-test/order-directory/v1\0",
    ),
    ...lineageKeyBytes(lineage),
    ...(ids.size === 0 ? [] : utf8(canonicalIds(ids))),
  ]);
  return deriveNodeRefBytes("directory", 1, canonical);
};

const sameNodeRef = (left: NodeRef, right: NodeRef): boolean =>
  left.family === right.family &&
  left.codec === right.codec &&
  left.canonicalLength === right.canonicalLength &&
  left.rootHash === right.rootHash;

const record = (value: unknown, path: string): Record<string, unknown> => {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new TypeError(`${path} must be an object`);
  return value as Record<string, unknown>;
};

const exact = (value: Record<string, unknown>, keys: readonly string[], path: string): void => {
  for (const key of Object.keys(value)) {
    if (!keys.includes(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
  for (const key of keys) {
    if (!(key in value)) throw new TypeError(`${path}.${key} is required but absent`);
  }
};

const string = (value: unknown, path: string): string => {
  if (typeof value !== "string" || value.length === 0) throw new TypeError(`${path} must be text`);
  return value;
};

const integer = (value: unknown, path: string, positive = false): number => {
  if (!Number.isSafeInteger(value) || (value as number) < (positive ? 1 : 0))
    throw new TypeError(`${path} must be a ${positive ? "positive" : "non-negative"} safe integer`);
  return value as number;
};

const boundedInteger = (
  value: unknown,
  maximum: number,
  path: string,
  positive = false,
): number => {
  const parsed = integer(value, path, positive);
  if (parsed > maximum) throw new TypeError(`${path} exceeds its integer range`);
  return parsed;
};

const bool = (value: unknown, path: string): boolean => {
  if (typeof value !== "boolean") throw new TypeError(`${path} must be boolean`);
  return value;
};

const list = <T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] => {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value.map((item, index) => parse(item, `${path}[${index}]`));
};

const select = <T extends string>(value: unknown, values: readonly T[], path: string): T => {
  if (typeof value !== "string" || !values.includes(value as T))
    throw new TypeError(`${path} must be one of ${values.join(", ")}`);
  return value as T;
};

const hex = (value: unknown, path: string): string => {
  const parsed = string(value, path);
  if (!/^(?:[0-9a-f]{2})+$/.test(parsed))
    throw new TypeError(`${path} must be canonical hex bytes`);
  return parsed;
};

const fixedHex = (value: unknown, bytes: number, path: string): string => {
  const parsed = hex(value, path);
  if (parsed.length !== bytes * 2)
    throw new TypeError(`${path} must encode exactly ${bytes} bytes`);
  return parsed;
};

const lineage = (value: unknown, path: string): string => {
  const parsed = string(value, path);
  const byteLength = utf8(parsed).length;
  if (byteLength > 65_535) throw new TypeError(`${path} exceeds 65535 UTF-8 bytes`);
  return parsed;
};

const fieldLineage = (value: unknown, path: string): FieldLineage => {
  const input = record(value, path);
  const kind = select(input.kind, ["final", "provisional"] as const, `${path}.kind`);
  if (kind === "final") {
    exact(input, ["kind", "table", "hostedRowId", "field"], path);
    return {
      kind,
      table: string(input.table, `${path}.table`),
      hostedRowId: string(input.hostedRowId, `${path}.hostedRowId`),
      field: string(input.field, `${path}.field`),
    };
  }
  exact(input, ["kind", "digestHex"], path);
  return { kind, digestHex: fixedHex(input.digestHex, 32, `${path}.digestHex`) };
};

const nullableString = (value: unknown, path: string): string | null =>
  value === null ? null : string(value, path);

const commitValue = (value: string | null): bigint => (value === null ? -1n : BigInt(value));
const I64_MAX = 9_223_372_036_854_775_807n;
const U64_MAX = 18_446_744_073_709_551_615n;
const U32_MAX = 4_294_967_295;
const decimal = (value: unknown, maximum: bigint, path: string): string => {
  if (typeof value !== "string" || !/^(?:0|[1-9][0-9]*)$/.test(value))
    throw new TypeError(`${path} must be a canonical nonnegative decimal string`);
  if (BigInt(value) > maximum) throw new TypeError(`${path} exceeds its integer range`);
  return value;
};

const parseMember = (value: unknown, path: string): FeedMember => {
  const input = record(value, path);
  exact(input, ["id", "disposition", "effect"], path);
  const disposition = select(
    input.disposition,
    [...TERMINAL_DISPOSITIONS, "duplicate"],
    `${path}.disposition`,
  );
  const effect = select(input.effect, ["value", "none"], `${path}.effect`);
  if (disposition !== "applied" && effect !== "none")
    throw new TypeError(`${path}.effect must be none for a non-applied member`);
  return { id: string(input.id, `${path}.id`), disposition, effect };
};

const parseFeedOperation = (value: unknown, path: string): FeedOperation => {
  const input = record(value, path);
  const type = string(input.type, `${path}.type`);
  switch (type) {
    case "beginAdmission":
      exact(input, ["type", "tx", "replica", "actor", "bundle", "members"], path);
      return {
        type,
        tx: string(input.tx, `${path}.tx`),
        replica: string(input.replica, `${path}.replica`),
        actor: string(input.actor, `${path}.actor`),
        bundle: string(input.bundle, `${path}.bundle`),
        members: list(input.members, `${path}.members`, parseMember),
      };
    case "commitAdmission":
      exact(input, ["type", "tx"], path);
      return { type, tx: string(input.tx, `${path}.tx`) };
    case "abortAdmission":
      exact(input, ["type", "tx"], path);
      return { type, tx: string(input.tx, `${path}.tx`) };
    case "pull":
      exact(input, ["type", "replica", "limit", "page"], path);
      return {
        type,
        replica: string(input.replica, `${path}.replica`),
        limit: integer(input.limit, `${path}.limit`, true),
        page: string(input.page, `${path}.page`),
      };
    case "receipt":
      exact(input, ["type", "replica", "page", "tamper"], path);
      return {
        type,
        replica: string(input.replica, `${path}.replica`),
        page: string(input.page, `${path}.page`),
        tamper: select(
          input.tamper,
          ["none", "skipFirst", "reorder", "count", "digest", "capsule", "dropCapsule"],
          `${path}.tamper`,
        ),
      };
    case "dropPage":
      exact(input, ["type", "page"], path);
      return { type, page: string(input.page, `${path}.page`) };
    case "reopen":
      exact(input, ["type", "replica"], path);
      return { type, replica: string(input.replica, `${path}.replica`) };
    case "checkpoint":
      exact(input, ["type", "replica", "checkpoint"], path);
      return {
        type,
        replica: string(input.replica, `${path}.replica`),
        checkpoint: string(input.checkpoint, `${path}.checkpoint`),
      };
    case "resumeFromContext":
      exact(input, ["type", "replica", "group"], path);
      return {
        type,
        replica: string(input.replica, `${path}.replica`),
        group: string(input.group, `${path}.group`),
      };
    case "hostedRead":
      exact(input, ["type", "bound", "read"], path);
      return {
        type,
        bound: integer(input.bound, `${path}.bound`, true),
        read: string(input.read, `${path}.read`),
      };
    default:
      throw new TypeError(`${path}.type is unsupported`);
  }
};

const parseNodeOperation = (value: unknown, path: string): NodeOperation => {
  const input = record(value, path);
  const type = string(input.type, `${path}.type`);
  switch (type) {
    case "beginPush":
      exact(input, ["type", "tx", "exactRetry", "checkpointSuperseded"], path);
      return {
        type,
        tx: string(input.tx, `${path}.tx`),
        exactRetry: bool(input.exactRetry, `${path}.exactRetry`),
        checkpointSuperseded: bool(input.checkpointSuperseded, `${path}.checkpointSuperseded`),
      };
    case "createNode":
      exact(input, ["type", "tx", "id", "family", "codec", "bytesHex"], path);
      return {
        type,
        tx: string(input.tx, `${path}.tx`),
        id: string(input.id, `${path}.id`),
        family: select(input.family, NODE_FAMILIES, `${path}.family`),
        codec: integer(input.codec, `${path}.codec`),
        bytesHex: hex(input.bytesHex, `${path}.bytesHex`),
      };
    case "readNode":
      exact(input, ["type", "tx", "id"], path);
      return {
        type,
        tx: string(input.tx, `${path}.tx`),
        id: string(input.id, `${path}.id`),
      };
    case "commitPush":
      exact(input, ["type", "tx"], path);
      return { type, tx: string(input.tx, `${path}.tx`) };
    case "publishRoot":
      exact(input, ["type", "root", "node", "hint"], path);
      return {
        type,
        root: string(input.root, `${path}.root`),
        node: string(input.node, `${path}.node`),
        hint: nullableString(input.hint, `${path}.hint`),
      };
    case "readRoot":
      exact(input, ["type", "root"], path);
      return { type, root: string(input.root, `${path}.root`) };
    case "corruptPhysical":
      exact(input, ["type", "id", "bytesHex"], path);
      return {
        type,
        id: string(input.id, `${path}.id`),
        bytesHex: hex(input.bytesHex, `${path}.bytesHex`),
      };
    default:
      throw new TypeError(`${path}.type is unsupported`);
  }
};

const parseNodeRef = (value: unknown, path: string): NodeRef => {
  const input = record(value, path);
  exact(input, ["family", "codec", "canonicalLength", "rootHash"], path);
  const rootHash = fixedHex(input.rootHash, 32, `${path}.rootHash`);
  return {
    family: select(input.family, NODE_FAMILIES, `${path}.family`),
    codec: boundedInteger(input.codec, 65_535, `${path}.codec`),
    canonicalLength: boundedInteger(input.canonicalLength, U32_MAX, `${path}.canonicalLength`),
    rootHash,
  };
};

const parseCanonicalFeedMember = (value: unknown, path: string): CanonicalFeedMember => {
  const input = record(value, path);
  exact(input, ["groupIdHex", "disposition", "capsuleDigestHex"], path);
  const groupIdHex = fixedHex(input.groupIdHex, 24, `${path}.groupIdHex`);
  if (/^0{32}/.test(groupIdHex)) throw new TypeError(`${path}.groupIdHex has a zero actor`);
  return {
    groupIdHex,
    disposition: select(input.disposition, DURABLE_SETTLEMENT_DISPOSITIONS, `${path}.disposition`),
    capsuleDigestHex: fixedHex(input.capsuleDigestHex, 32, `${path}.capsuleDigestHex`),
  };
};

const parseFeedEntryVector = (value: unknown, path: string): FeedEntryVector => {
  const input = record(value, path);
  exact(
    input,
    ["name", "lineage", "epoch", "committedAt", "outerOwnerHex", "members", "expected"],
    path,
  );
  const members = list(input.members, `${path}.members`, parseCanonicalFeedMember);
  if (members.length === 0 || members.length > 65_535)
    throw new TypeError(`${path}.members must contain between 1 and 65535 members`);
  if (new Set(members.map((member) => member.groupIdHex)).size !== members.length)
    throw new TypeError(`${path}.members contains a duplicate group id`);
  const expectedInput = record(input.expected, `${path}.expected`);
  exact(expectedInput, ["scopeHex", "entryHex", "entryDigest", "d0", "d1"], `${path}.expected`);
  const vector: FeedEntryVector = {
    name: string(input.name, `${path}.name`),
    lineage: fieldLineage(input.lineage, `${path}.lineage`),
    epoch: decimal(input.epoch, U64_MAX, `${path}.epoch`),
    committedAt: decimal(input.committedAt, I64_MAX, `${path}.committedAt`),
    outerOwnerHex: fixedHex(input.outerOwnerHex, 32, `${path}.outerOwnerHex`),
    members,
    expected: {
      scopeHex: hex(expectedInput.scopeHex, `${path}.expected.scopeHex`),
      entryHex: hex(expectedInput.entryHex, `${path}.expected.entryHex`),
      entryDigest: fixedHex(expectedInput.entryDigest, 32, `${path}.expected.entryDigest`),
      d0: fixedHex(expectedInput.d0, 32, `${path}.expected.d0`),
      d1: fixedHex(expectedInput.d1, 32, `${path}.expected.d1`),
    },
  };
  const derived = deriveFeedEntryVector(vector);
  if (JSON.stringify(vector.expected) !== JSON.stringify(derived))
    throw new TypeError(`${path}.expected does not reproduce the canonical feed entry`);
  return vector;
};

const parseNodeContentVector = (value: unknown, path: string): NodeContentVector => {
  const input = record(value, path);
  exact(input, ["name", "family", "codec", "bytesHex", "expected"], path);
  const family = select(input.family, NODE_FAMILIES, `${path}.family`);
  const codec = boundedInteger(input.codec, 65_535, `${path}.codec`);
  const bytesHex = hex(input.bytesHex, `${path}.bytesHex`);
  const expectedInput = record(input.expected, `${path}.expected`);
  exact(
    expectedInput,
    ["family", "codec", "canonicalLength", "rootHash", "refHex"],
    `${path}.expected`,
  );
  const expectedRef = parseNodeRef(
    {
      family: expectedInput.family,
      codec: expectedInput.codec,
      canonicalLength: expectedInput.canonicalLength,
      rootHash: expectedInput.rootHash,
    },
    `${path}.expected`,
  );
  const refHex = fixedHex(expectedInput.refHex, 39, `${path}.expected.refHex`);
  const derived = deriveNodeRef(family, codec, bytesHex);
  if (!sameNodeRef(expectedRef, derived) || refHex !== encodeNodeRef(derived))
    throw new TypeError(`${path}.expected does not reproduce the canonical NodeRef`);
  return {
    name: string(input.name, `${path}.name`),
    family,
    codec,
    bytesHex,
    expected: { ...expectedRef, refHex },
  };
};

const parseNodeRefEncodingVector = (value: unknown, path: string): NodeRefEncodingVector => {
  const input = record(value, path);
  exact(input, ["name", "ref", "expectedHex"], path);
  const ref = parseNodeRef(input.ref, `${path}.ref`);
  const expectedHex = fixedHex(input.expectedHex, 39, `${path}.expectedHex`);
  if (expectedHex !== encodeNodeRef(ref))
    throw new TypeError(`${path}.expectedHex does not reproduce the canonical NodeRef bytes`);
  return { name: string(input.name, `${path}.name`), ref, expectedHex };
};

const parseVectors = (value: unknown, path: string): NativeComponentFixture["vectors"] => {
  const input = record(value, path);
  exact(input, ["genesis", "feedEntries", "nodeContent", "nodeRefEncoding", "integerBounds"], path);
  const genesis = record(input.genesis, `${path}.genesis`);
  exact(
    genesis,
    [
      "lineage",
      "epoch",
      "throughCommitTs",
      "entryCount",
      "prefixDigest",
      "contextRoot",
      "stateRoot",
      "pageDirectoryRoot",
      "orderDirectoryRoot",
    ],
    `${path}.genesis`,
  );
  if (genesis.throughCommitTs !== null)
    throw new TypeError(`${path}.genesis.throughCommitTs must be null`);
  const prefixDigest = string(genesis.prefixDigest, `${path}.genesis.prefixDigest`);
  if (!/^[0-9a-f]{64}$/.test(prefixDigest))
    throw new TypeError(`${path}.genesis.prefixDigest is not canonical`);
  const context = string(genesis.contextRoot, `${path}.genesis.contextRoot`);
  if (!/^cc1_[0-9a-f]{64}$/.test(context))
    throw new TypeError(`${path}.genesis.contextRoot is not canonical`);
  const feedEntries = list(input.feedEntries, `${path}.feedEntries`, parseFeedEntryVector);
  if (
    feedEntries.length !== DURABLE_SETTLEMENT_DISPOSITIONS.length ||
    feedEntries.some(
      (vector, index) => vector.members[0]?.disposition !== DURABLE_SETTLEMENT_DISPOSITIONS[index],
    )
  )
    throw new TypeError(
      `${path}.feedEntries must cover all durable settlement dispositions in tag order`,
    );
  const nodeRefEncoding = list(
    input.nodeRefEncoding,
    `${path}.nodeRefEncoding`,
    parseNodeRefEncodingVector,
  );
  if (
    nodeRefEncoding.length < NODE_FAMILIES.length ||
    NODE_FAMILIES.some((family, index) => nodeRefEncoding[index]?.ref.family !== family)
  )
    throw new TypeError(`${path}.nodeRefEncoding must cover all node families in tag order`);
  return {
    genesis: {
      lineage: fieldLineage(genesis.lineage, `${path}.genesis.lineage`),
      epoch: decimal(genesis.epoch, U64_MAX, `${path}.genesis.epoch`),
      throughCommitTs: null,
      entryCount: decimal(genesis.entryCount, U64_MAX, `${path}.genesis.entryCount`),
      prefixDigest,
      contextRoot: context,
      stateRoot: parseNodeRef(genesis.stateRoot, `${path}.genesis.stateRoot`),
      pageDirectoryRoot: parseNodeRef(
        genesis.pageDirectoryRoot,
        `${path}.genesis.pageDirectoryRoot`,
      ),
      orderDirectoryRoot: parseNodeRef(
        genesis.orderDirectoryRoot,
        `${path}.genesis.orderDirectoryRoot`,
      ),
    },
    feedEntries,
    nodeContent: list(input.nodeContent, `${path}.nodeContent`, parseNodeContentVector),
    nodeRefEncoding,
    integerBounds: parseIntegerBounds(input.integerBounds, `${path}.integerBounds`),
  };
};

const parseIntegerBounds = (
  value: unknown,
  path: string,
): { commitTs: string; entryCount: string } => {
  const input = record(value, path);
  exact(input, ["commitTs", "entryCount"], path);
  return {
    commitTs: decimal(input.commitTs, I64_MAX, `${path}.commitTs`),
    entryCount: decimal(input.entryCount, U64_MAX, `${path}.entryCount`),
  };
};

const METER_KEYS = [
  "pointLookups",
  "indexedRangeLookups",
  "documentsRead",
  "bytesRead",
  "canonicalBytesDecoded",
  "recordsDecoded",
  "immutableNodesRead",
  "immutableNodesWritten",
  "hashesComputed",
  "documentsWritten",
  "documentsDeleted",
] as const satisfies readonly (keyof AccessMeters)[];

const parseNullableDecimal = (value: unknown, path: string): string | null =>
  value === null ? null : decimal(value, I64_MAX, path);

const parseStorePrefixWire = (value: unknown, path: string): StorePrefixWire => {
  const input = record(value, path);
  exact(
    input,
    [
      "throughCommitTs",
      "entryCount",
      "prefixDigest",
      "contextRoot",
      "stateRoot",
      "pageDirectoryRoot",
      "orderDirectoryRoot",
    ],
    path,
  );
  return {
    throughCommitTs: parseNullableDecimal(input.throughCommitTs, `${path}.throughCommitTs`),
    entryCount: decimal(input.entryCount, U64_MAX, `${path}.entryCount`),
    prefixDigest: string(input.prefixDigest, `${path}.prefixDigest`),
    contextRoot: string(input.contextRoot, `${path}.contextRoot`),
    stateRoot: string(input.stateRoot, `${path}.stateRoot`),
    pageDirectoryRoot: string(input.pageDirectoryRoot, `${path}.pageDirectoryRoot`),
    orderDirectoryRoot: string(input.orderDirectoryRoot, `${path}.orderDirectoryRoot`),
  };
};

const storePrefixFromWire = (prefix: StorePrefixWire): StoreFeedPrefix => ({
  throughCommitTs: prefix.throughCommitTs === null ? null : BigInt(prefix.throughCommitTs),
  entryCount: BigInt(prefix.entryCount),
  prefixDigest: prefix.prefixDigest,
  contextRoot: prefix.contextRoot,
  stateRoot: prefix.stateRoot,
  pageDirectoryRoot: prefix.pageDirectoryRoot,
  orderDirectoryRoot: prefix.orderDirectoryRoot,
});

const storePrefixToWire = (prefix: StoreFeedPrefix): StorePrefixWire => ({
  throughCommitTs: prefix.throughCommitTs?.toString() ?? null,
  entryCount: prefix.entryCount.toString(),
  prefixDigest: prefix.prefixDigest,
  contextRoot: prefix.contextRoot,
  stateRoot: prefix.stateRoot,
  pageDirectoryRoot: prefix.pageDirectoryRoot,
  orderDirectoryRoot: prefix.orderDirectoryRoot,
});

const parseStoreFeedWire = (value: unknown, path: string): StoreFeedWire => {
  const input = record(value, path);
  exact(input, ["id", "lineage", "epoch", "committedAt", "entryDigest"], path);
  return {
    id: string(input.id, `${path}.id`),
    lineage: lineage(input.lineage, `${path}.lineage`),
    epoch: decimal(input.epoch, U64_MAX, `${path}.epoch`),
    committedAt: decimal(input.committedAt, I64_MAX, `${path}.committedAt`),
    entryDigest: string(input.entryDigest, `${path}.entryDigest`),
  };
};

const storeFeedFromWire = (row: StoreFeedWire): FeedRecord => ({
  ...row,
  epoch: BigInt(row.epoch),
  committedAt: BigInt(row.committedAt),
});

const storeFeedToWire = (row: FeedRecord): StoreFeedWire => ({
  ...row,
  epoch: row.epoch.toString(),
  committedAt: row.committedAt.toString(),
});

const parseStoreBaseWire = (value: unknown, path: string): StoreBaseWire => {
  const input = record(value, path);
  exact(input, ["source", "rowId", "prefix"], path);
  return {
    source: select(input.source, ["genesis", "checkpoint", "confirmedReplica"], `${path}.source`),
    rowId: nullableString(input.rowId, `${path}.rowId`),
    prefix: parseStorePrefixWire(input.prefix, `${path}.prefix`),
  };
};

const parseStoreResultWire = (value: unknown, path: string): StoreResultWire => {
  const input = record(value, path);
  const status = select(input.status, ["current", "catchUp", "invariantError"], `${path}.status`);
  if (status === "invariantError") {
    exact(input, ["status", "message"], path);
    return { status, message: string(input.message, `${path}.message`) };
  }
  if (status === "catchUp") {
    exact(input, ["status", "upperCommitTs", "base"], path);
    return {
      status,
      upperCommitTs: decimal(input.upperCommitTs, I64_MAX, `${path}.upperCommitTs`),
      base: parseStoreBaseWire(input.base, `${path}.base`),
    };
  }
  exact(input, ["status", "upperCommitTs", "base", "materialized"], path);
  const materialized = record(input.materialized, `${path}.materialized`);
  exact(materialized, ["base", "suffix"], `${path}.materialized`);
  return {
    status,
    upperCommitTs: parseNullableDecimal(input.upperCommitTs, `${path}.upperCommitTs`),
    base: parseStoreBaseWire(input.base, `${path}.base`),
    materialized: {
      base: parseStorePrefixWire(materialized.base, `${path}.materialized.base`),
      suffix: list(materialized.suffix, `${path}.materialized.suffix`, parseStoreFeedWire),
    },
  };
};

const parseStoreScopeWire = (value: unknown, path: string): StoreScopeWire => {
  const input = record(value, path);
  exact(input, ["lineage", "epoch"], path);
  return {
    lineage: input.lineage === null ? null : lineage(input.lineage, `${path}.lineage`),
    epoch: input.epoch === null ? null : decimal(input.epoch, U64_MAX, `${path}.epoch`),
  };
};

const parseStoreAccessWire = (value: unknown, path: string): StoreAccessWire => {
  const input = record(value, path);
  const kind = select(input.kind, ["range", "point"], `${path}.kind`);
  if (kind === "point") {
    exact(
      input,
      ["kind", "table", "key", "result", "returnedIds", "documentsRead", "bytesRead"],
      path,
    );
    return {
      kind,
      table: select(input.table, ["fieldHeads"], `${path}.table`),
      key: string(input.key, `${path}.key`),
      result: select(input.result, ["hit", "miss"], `${path}.result`),
      returnedIds: list(input.returnedIds, `${path}.returnedIds`, string),
      documentsRead: integer(input.documentsRead, `${path}.documentsRead`),
      bytesRead: integer(input.bytesRead, `${path}.bytesRead`),
    };
  }
  exact(
    input,
    [
      "kind",
      "purpose",
      "table",
      "index",
      "scope",
      "lowerExclusive",
      "upperInclusive",
      "order",
      "take",
      "returnedIds",
      "documentsRead",
      "bytesRead",
    ],
    path,
  );
  return {
    kind,
    purpose: select(
      input.purpose,
      ["latestFeed", "checkpointBase", "confirmedReplicaBase", "suffix"],
      `${path}.purpose`,
    ),
    table: select(
      input.table,
      ["checkpoints", "confirmedReplicas", "feedEntries"],
      `${path}.table`,
    ),
    index: select(
      input.index,
      [
        "by_lineage_epoch_through",
        "by_lineage_epoch_confirmed_through",
        "by_lineage_epoch_committed_at",
      ],
      `${path}.index`,
    ),
    scope: parseStoreScopeWire(input.scope, `${path}.scope`),
    lowerExclusive: parseNullableDecimal(input.lowerExclusive, `${path}.lowerExclusive`),
    upperInclusive: parseNullableDecimal(input.upperInclusive, `${path}.upperInclusive`),
    order: select(input.order, ["asc", "desc"], `${path}.order`),
    take: integer(input.take, `${path}.take`, true),
    returnedIds: list(input.returnedIds, `${path}.returnedIds`, string),
    documentsRead: integer(input.documentsRead, `${path}.documentsRead`),
    bytesRead: integer(input.bytesRead, `${path}.bytesRead`),
  };
};

const parseAccessMeters = (value: unknown, path: string): AccessMeters => {
  const input = record(value, path);
  exact(input, METER_KEYS, path);
  return Object.fromEntries(
    METER_KEYS.map((key) => [key, integer(input[key], `${path}.${key}`)]),
  ) as AccessMeters;
};

const parseStoreTraceWire = (value: unknown, path: string): StoreTraceWire => {
  const input = record(value, path);
  exact(input, ["result", "accesses", "meters"], path);
  return {
    result: parseStoreResultWire(input.result, `${path}.result`),
    accesses: list(input.accesses, `${path}.accesses`, parseStoreAccessWire),
    meters: parseAccessMeters(input.meters, `${path}.meters`),
  };
};

const parseStoreCase = (value: unknown, path: string): StoreCase => {
  const input = record(value, path);
  exact(input, ["name", "initialRows", "request", "expected", "mutants"], path);
  const initial = record(input.initialRows, `${path}.initialRows`);
  exact(initial, ["checkpoints", "confirmedReplicas", "feedEntries"], `${path}.initialRows`);
  const checkpoints = list(
    initial.checkpoints,
    `${path}.initialRows.checkpoints`,
    (item, itemPath) => {
      const row = record(item, itemPath);
      exact(row, ["id", "lineage", "epoch", "prefix"], itemPath);
      const prefix = parseStorePrefixWire(row.prefix, `${itemPath}.prefix`);
      if (prefix.throughCommitTs === null)
        throw new TypeError(`${itemPath}.prefix.throughCommitTs must not be null`);
      return {
        id: string(row.id, `${itemPath}.id`),
        lineage: lineage(row.lineage, `${itemPath}.lineage`),
        epoch: BigInt(decimal(row.epoch, U64_MAX, `${itemPath}.epoch`)),
        prefix: storePrefixFromWire(prefix) as StoreFeedPrefix & { throughCommitTs: bigint },
      };
    },
  );
  const confirmedReplicas = list(
    initial.confirmedReplicas,
    `${path}.initialRows.confirmedReplicas`,
    (item, itemPath) => {
      const row = record(item, itemPath);
      exact(
        row,
        ["id", "replica", "lineage", "epoch", "confirmed", "working", "publishedContextRoot"],
        itemPath,
      );
      const confirmed =
        row.confirmed === null
          ? null
          : parseStorePrefixWire(row.confirmed, `${itemPath}.confirmed`);
      if (confirmed?.throughCommitTs === null)
        throw new TypeError(`${itemPath}.confirmed.throughCommitTs must not be null`);
      return {
        id: string(row.id, `${itemPath}.id`),
        replica: string(row.replica, `${itemPath}.replica`),
        lineage: lineage(row.lineage, `${itemPath}.lineage`),
        epoch: BigInt(decimal(row.epoch, U64_MAX, `${itemPath}.epoch`)),
        confirmed: confirmed
          ? (storePrefixFromWire(confirmed) as StoreFeedPrefix & { throughCommitTs: bigint })
          : null,
        working:
          row.working === null
            ? null
            : storePrefixFromWire(parseStorePrefixWire(row.working, `${itemPath}.working`)),
        publishedContextRoot:
          row.publishedContextRoot === null
            ? null
            : string(row.publishedContextRoot, `${itemPath}.publishedContextRoot`),
      };
    },
  );
  const requestInput = record(input.request, `${path}.request`);
  exact(requestInput, ["lineage", "epoch", "suffixBound", "genesis"], `${path}.request`);
  const genesis = parseStorePrefixWire(requestInput.genesis, `${path}.request.genesis`);
  if (genesis.throughCommitTs !== null)
    throw new TypeError(`${path}.request.genesis.throughCommitTs must be null`);
  const expectedInput = record(input.expected, `${path}.expected`);
  exact(
    expectedInput,
    ["result", "accesses", "meters", "traceHex", "traceHash"],
    `${path}.expected`,
  );
  const expected = parseStoreTraceWire(
    {
      result: expectedInput.result,
      accesses: expectedInput.accesses,
      meters: expectedInput.meters,
    },
    `${path}.expected`,
  );
  const traceHex = hex(expectedInput.traceHex, `${path}.expected.traceHex`);
  const traceHash = fixedHex(expectedInput.traceHash, 32, `${path}.expected.traceHash`);
  if (hashBytes(rawHex(traceHex)) !== traceHash)
    throw new TypeError(`${path}.expected trace bytes do not match traceHash`);
  const derivedTrace = deriveStoreTraceEncoding(expected);
  if (traceHex !== derivedTrace.traceHex || traceHash !== derivedTrace.traceHash)
    throw new TypeError(`${path}.expected trace commitment does not encode the expected trace`);
  return {
    name: string(input.name, `${path}.name`),
    initialRows: {
      checkpoints,
      confirmedReplicas,
      feedEntries: list(initial.feedEntries, `${path}.initialRows.feedEntries`, (item, itemPath) =>
        storeFeedFromWire(parseStoreFeedWire(item, itemPath)),
      ),
    },
    request: {
      lineage: lineage(requestInput.lineage, `${path}.request.lineage`),
      epoch: BigInt(decimal(requestInput.epoch, U64_MAX, `${path}.request.epoch`)),
      suffixBound: integer(requestInput.suffixBound, `${path}.request.suffixBound`),
      genesis: storePrefixFromWire(genesis) as StoreFeedPrefix & { throughCommitTs: null },
    },
    expected: { ...expected, traceHex, traceHash },
    mutants: list(input.mutants, `${path}.mutants`, (item, itemPath) => {
      const mutant = record(item, itemPath);
      exact(mutant, ["mode", "traceHash"], itemPath);
      return {
        mode: select(mutant.mode, ["allReplica", "allHistory", "sharedHead"], `${itemPath}.mode`),
        traceHash: fixedHex(mutant.traceHash, 32, `${itemPath}.traceHash`),
      };
    }),
  };
};

const parseLogicalTrace = (value: unknown, path: string): LogicalTrace => {
  const input = record(value, path);
  exact(input, ["operation", "outcome", "reads", "writes", "facts"], path);
  return {
    operation: string(input.operation, `${path}.operation`),
    outcome: string(input.outcome, `${path}.outcome`),
    reads: list(input.reads, `${path}.reads`, string),
    writes: list(input.writes, `${path}.writes`, string),
    facts: record(input.facts, `${path}.facts`),
  };
};

const parseNodeAccess = (value: unknown, path: string): NodeAccess => {
  const input = record(value, path);
  exact(
    input,
    ["kind", "purpose", "index", "unique", "take", "returnedIds", "documentsRead"],
    path,
  );
  const kind = select(input.kind, ["point", "range"], `${path}.kind`);
  const purpose = select(input.purpose, ["physicalHint", "completeNodeRef"], `${path}.purpose`);
  const index = select(input.index, ["by_id", "by_family_codec_length_hash"], `${path}.index`);
  if (
    (kind === "point") !== (purpose === "physicalHint") ||
    (kind === "point") !== (index === "by_id")
  )
    throw new TypeError(`${path} carries an inconsistent access kind`);
  return {
    kind,
    purpose,
    index,
    unique: bool(input.unique, `${path}.unique`),
    take: integer(input.take, `${path}.take`, true),
    returnedIds: list(input.returnedIds, `${path}.returnedIds`, string),
    documentsRead: integer(input.documentsRead, `${path}.documentsRead`),
  };
};

const NODE_METER_KEYS = [
  "pointLookups",
  "indexedRangeLookups",
  "documentsRead",
  "nodesWritten",
  "nodesDeleted",
  "checkpointsDeleted",
] as const satisfies readonly (keyof NodeMeters)[];

const parseNodeTrace = (value: unknown, path: string): NodeAcceptanceTrace => {
  const input = record(value, path);
  exact(input, ["operations", "accesses", "meters", "finalNodes"], path);
  const meters = record(input.meters, `${path}.meters`);
  exact(meters, NODE_METER_KEYS, `${path}.meters`);
  return {
    operations: list(input.operations, `${path}.operations`, parseLogicalTrace),
    accesses: list(input.accesses, `${path}.accesses`, parseNodeAccess),
    meters: Object.fromEntries(
      NODE_METER_KEYS.map((key) => [key, integer(meters[key], `${path}.meters.${key}`)]),
    ) as NodeMeters,
    finalNodes: list(input.finalNodes, `${path}.finalNodes`, string),
  };
};

const parseNodeCase = (value: unknown, path: string): NodeCase => {
  const input = record(value, path);
  exact(input, ["name", "operations", "expected", "mutants"], path);
  const expectedInput = record(input.expected, `${path}.expected`);
  exact(
    expectedInput,
    ["operations", "accesses", "meters", "finalNodes", "traceHex", "traceHash"],
    `${path}.expected`,
  );
  const expected = parseNodeTrace(
    {
      operations: expectedInput.operations,
      accesses: expectedInput.accesses,
      meters: expectedInput.meters,
      finalNodes: expectedInput.finalNodes,
    },
    `${path}.expected`,
  );
  const traceHex = hex(expectedInput.traceHex, `${path}.expected.traceHex`);
  const traceHash = fixedHex(expectedInput.traceHash, 32, `${path}.expected.traceHash`);
  if (hashBytes(rawHex(traceHex)) !== traceHash)
    throw new TypeError(`${path}.expected trace bytes do not match traceHash`);
  const derivedTrace = deriveNodeTraceEncoding(expected);
  if (traceHex !== derivedTrace.traceHex || traceHash !== derivedTrace.traceHash)
    throw new TypeError(`${path}.expected trace commitment does not encode the expected trace`);
  return {
    name: string(input.name, `${path}.name`),
    operations: list(input.operations, `${path}.operations`, parseNodeOperation),
    expected: { ...expected, traceHex, traceHash },
    mutants: list(input.mutants, `${path}.mutants`, (item, itemPath) => {
      const mutant = record(item, itemPath);
      exact(mutant, ["mode", "traceHash"], itemPath);
      return {
        mode: select(
          mutant.mode,
          ["uniqueIndex", "scanPastCorrupt", "deleteLast", "doubleDelete"],
          `${itemPath}.mode`,
        ),
        traceHash: fixedHex(mutant.traceHash, 32, `${itemPath}.traceHash`),
      };
    }),
  };
};

const LAYOUT_TARGETS = [16_384, 32_768, 65_536, 131_072] as const;
const LAYOUT_COPY_LEAVES = 256;
const CONVEX_DOCUMENT_LIMIT_BYTES = 1_048_576;
const CONVEX_WRITE_BUDGET_BYTES = 16_777_216;

const parseLayoutRow = (value: unknown, path: string): LayoutRowTemplate => {
  const input = record(value, path);
  const kind = select(input.kind, LAYOUT_ROW_KINDS, `${path}.kind`);
  exact(input, ["kind", "family", "codec", "rootHashHex"], path);
  const family = select(input.family, NODE_FAMILIES, `${path}.family`);
  const expectedFamily: NodeFamily = {
    stateNode: "state",
    directoryNode: "directory",
    textNode: "text",
    valueNode: "value",
  }[kind] as NodeFamily;
  if (family !== expectedFamily)
    throw new TypeError(`${path}.family must be ${expectedFamily} for ${kind}`);
  return {
    kind,
    family,
    codec: boundedInteger(input.codec, 65_535, `${path}.codec`),
    rootHashHex: fixedHex(input.rootHashHex, 32, `${path}.rootHashHex`),
  };
};

const parseLayoutMeasurement = (value: unknown, path: string): LayoutMeasurement => {
  const input = record(value, path);
  exact(
    input,
    [
      "rowKind",
      "targetBytes",
      "effectivePayloadBytes",
      "rowsPerLeaf",
      "rowBytes",
      "leafBytes",
      "rowOverheadBytes",
      "copyLeaves",
      "copyDocuments",
      "copyBytes",
      "documentLimitBytes",
      "writeBudgetBytes",
      "documentStatus",
      "writeStatus",
    ],
    path,
  );
  return {
    rowKind: select(input.rowKind, LAYOUT_ROW_KINDS, `${path}.rowKind`),
    targetBytes: integer(input.targetBytes, `${path}.targetBytes`, true),
    effectivePayloadBytes: integer(
      input.effectivePayloadBytes,
      `${path}.effectivePayloadBytes`,
      true,
    ),
    rowsPerLeaf: integer(input.rowsPerLeaf, `${path}.rowsPerLeaf`, true),
    rowBytes: integer(input.rowBytes, `${path}.rowBytes`, true),
    leafBytes: integer(input.leafBytes, `${path}.leafBytes`, true),
    rowOverheadBytes: integer(input.rowOverheadBytes, `${path}.rowOverheadBytes`),
    copyLeaves: integer(input.copyLeaves, `${path}.copyLeaves`, true),
    copyDocuments: integer(input.copyDocuments, `${path}.copyDocuments`, true),
    copyBytes: integer(input.copyBytes, `${path}.copyBytes`, true),
    documentLimitBytes: integer(input.documentLimitBytes, `${path}.documentLimitBytes`, true),
    writeBudgetBytes: integer(input.writeBudgetBytes, `${path}.writeBudgetBytes`, true),
    documentStatus: select(input.documentStatus, ["fits", "exceeds"], `${path}.documentStatus`),
    writeStatus: select(
      input.writeStatus,
      ["candidateRange", "consumesBudget", "exceedsBudget"],
      `${path}.writeStatus`,
    ),
  };
};

const parseLayoutMeasurements = (value: unknown, path: string): LayoutMeasurements => {
  const input = record(value, path);
  exact(
    input,
    [
      "oracle",
      "status",
      "copyLeaves",
      "documentLimitBytes",
      "writeBudgetBytes",
      "targets",
      "rows",
      "expected",
      "mutants",
    ],
    path,
  );
  if (input.oracle !== "convex@1.45.0/getDocumentSize")
    throw new TypeError(`${path}.oracle is unsupported`);
  if (input.status !== "measurement-only-no-semantic-page-codec-credit")
    throw new TypeError(`${path}.status is unsupported`);
  const copyLeaves = integer(input.copyLeaves, `${path}.copyLeaves`, true);
  const documentLimitBytes = integer(input.documentLimitBytes, `${path}.documentLimitBytes`, true);
  const writeBudgetBytes = integer(input.writeBudgetBytes, `${path}.writeBudgetBytes`, true);
  if (
    copyLeaves !== LAYOUT_COPY_LEAVES ||
    documentLimitBytes !== CONVEX_DOCUMENT_LIMIT_BYTES ||
    writeBudgetBytes !== CONVEX_WRITE_BUDGET_BYTES
  )
    throw new TypeError(`${path} must retain the registered Convex 1.45 measurement constants`);
  const targets = list(input.targets, `${path}.targets`, (item, itemPath) =>
    integer(item, itemPath, true),
  );
  if (
    targets.length !== LAYOUT_TARGETS.length ||
    targets.some((target, index) => target !== LAYOUT_TARGETS[index])
  )
    throw new TypeError(`${path}.targets must be exactly 16, 32, 64, and 128 KiB`);
  const rows = list(input.rows, `${path}.rows`, parseLayoutRow);
  if (
    rows.length !== LAYOUT_ROW_KINDS.length ||
    rows.some((row, index) => row.kind !== LAYOUT_ROW_KINDS[index])
  )
    throw new TypeError(`${path}.rows must cover all representative row kinds in order`);

  const expectedInput = record(input.expected, `${path}.expected`);
  exact(expectedInput, ["measurements", "traceHex", "traceHash"], `${path}.expected`);
  const measurements = list(
    expectedInput.measurements,
    `${path}.expected.measurements`,
    parseLayoutMeasurement,
  );
  const expectedPairs = rows.flatMap((row) => targets.map((target) => `${row.kind}:${target}`));
  const actualPairs = measurements.map(({ rowKind, targetBytes }) => `${rowKind}:${targetBytes}`);
  if (JSON.stringify(actualPairs) !== JSON.stringify(expectedPairs))
    throw new TypeError(`${path}.expected.measurements must cover the row/target matrix in order`);
  const traceHex = hex(expectedInput.traceHex, `${path}.expected.traceHex`);
  const traceHash = fixedHex(expectedInput.traceHash, 32, `${path}.expected.traceHash`);
  if (hashBytes(rawHex(traceHex)) !== traceHash)
    throw new TypeError(`${path}.expected trace bytes do not match traceHash`);
  const derivedTrace = deriveLayoutTraceEncoding({ measurements });
  if (traceHex !== derivedTrace.traceHex || traceHash !== derivedTrace.traceHash)
    throw new TypeError(`${path}.expected trace commitment does not encode the expected trace`);

  const mutants = list(input.mutants, `${path}.mutants`, (item, itemPath) => {
    const mutant = record(item, itemPath);
    exact(mutant, ["mode", "traceHash"], itemPath);
    return {
      mode: select(mutant.mode, LAYOUT_MUTANTS, `${itemPath}.mode`),
      traceHash: fixedHex(mutant.traceHash, 32, `${itemPath}.traceHash`),
    };
  });
  if (
    mutants.length !== LAYOUT_MUTANTS.length ||
    mutants.some((mutant, index) => mutant.mode !== LAYOUT_MUTANTS[index])
  )
    throw new TypeError(`${path}.mutants must cover every layout mutant in order`);

  return {
    oracle: input.oracle,
    status: input.status,
    copyLeaves,
    documentLimitBytes,
    writeBudgetBytes,
    targets,
    rows,
    expected: { measurements, traceHex, traceHash },
    mutants,
  };
};

const accessToWire = (access: StoreAccess): StoreAccessWire =>
  access.kind === "point"
    ? { ...access, returnedIds: [...access.returnedIds] }
    : {
        ...access,
        scope: {
          lineage: access.scope.lineage,
          epoch: access.scope.epoch?.toString() ?? null,
        },
        lowerExclusive: access.lowerExclusive?.toString() ?? null,
        upperInclusive: access.upperInclusive?.toString() ?? null,
        returnedIds: [...access.returnedIds],
      };

const resultToWire = (result: NativeStoreReadResult): StoreResultWire => {
  const base: StoreBaseWire = {
    source: result.base.source,
    rowId: result.base.rowId,
    prefix: storePrefixToWire(result.base.prefix),
  };
  if (result.status === "catchUp")
    return { status: result.status, upperCommitTs: result.upperCommitTs.toString(), base };
  return {
    status: result.status,
    upperCommitTs: result.upperCommitTs?.toString() ?? null,
    base,
    materialized: {
      base: storePrefixToWire(result.materialized.base),
      suffix: result.materialized.suffix.map(storeFeedToWire),
    },
  };
};

export const executeStoreCase = (
  testCase: StoreCase,
  mutant?: NativeStoreMutant,
): StoreTraceWire => {
  try {
    const store = mutant
      ? createNativeStoreMutant(mutant, testCase.initialRows)
      : createNativeStore(testCase.initialRows);
    const result = store.readSourceFree(testCase.request);
    return {
      result: resultToWire(result),
      accesses: result.accesses.map(accessToWire),
      meters: result.meters,
    };
  } catch (error) {
    if (!(error instanceof NativeStoreInvariantError)) throw error;
    return {
      result: { status: "invariantError", message: error.message },
      accesses: error.accesses.map(accessToWire),
      meters: error.meters,
    };
  }
};

const payload = (bytes: number): ArrayBuffer => new ArrayBuffer(bytes);

const layoutRow = (template: LayoutRowTemplate, payloadBytes: number): Record<string, Value> => {
  return {
    family: BigInt(NODE_FAMILIES.indexOf(template.family)),
    codec: BigInt(template.codec),
    canonicalLength: BigInt(payloadBytes),
    rootHash: template.rootHashHex,
    bytes: payload(payloadBytes),
  };
};

const writeStatus = (
  copyBytes: number,
  writeBudgetBytes: number,
): LayoutMeasurement["writeStatus"] =>
  copyBytes < writeBudgetBytes
    ? "candidateRange"
    : copyBytes === writeBudgetBytes
      ? "consumesBudget"
      : "exceedsBudget";

const measureLayout = (
  config: LayoutMeasurements,
  template: LayoutRowTemplate,
  targetBytes: number,
  mutant?: LayoutMutant,
): LayoutMeasurement => {
  const effectivePayloadBytes =
    mutant === "oneMiBHotTarget" ? config.documentLimitBytes : targetBytes;
  const scalarPerRow = mutant === "scalarPerRowText" && template.kind === "textNode";
  const rowsPerLeaf = scalarPerRow ? effectivePayloadBytes : 1;
  const measuredRowBytes = getDocumentSize(
    layoutRow(template, scalarPerRow ? 1 : effectivePayloadBytes),
  );
  const rowBytes = mutant === "ignoreConvexRowOverhead" ? effectivePayloadBytes : measuredRowBytes;
  const leafBytes = rowBytes * rowsPerLeaf;
  const copyDocuments = config.copyLeaves * rowsPerLeaf;
  const copyBytes = leafBytes * config.copyLeaves;
  return {
    rowKind: template.kind,
    targetBytes,
    effectivePayloadBytes,
    rowsPerLeaf,
    rowBytes,
    leafBytes,
    rowOverheadBytes: leafBytes - effectivePayloadBytes,
    copyLeaves: config.copyLeaves,
    copyDocuments,
    copyBytes,
    documentLimitBytes: config.documentLimitBytes,
    writeBudgetBytes: config.writeBudgetBytes,
    documentStatus: rowBytes <= config.documentLimitBytes ? "fits" : "exceeds",
    writeStatus: writeStatus(copyBytes, config.writeBudgetBytes),
  };
};

export const executeLayoutMeasurements = (
  config: LayoutMeasurements,
  mutant?: LayoutMutant,
): LayoutAcceptanceTrace => ({
  measurements: config.rows.flatMap((row) =>
    config.targets.map((target) => measureLayout(config, row, target, mutant)),
  ),
});

const canonicalJsonValue = (value: unknown): unknown => {
  if (Array.isArray(value)) return value.map(canonicalJsonValue);
  if (value !== null && typeof value === "object")
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>)
        .sort(([left], [right]) => compareUtf8(left, right))
        .map(([key, part]) => [key, canonicalJsonValue(part)]),
    );
  return value;
};

export const deriveStoreTraceEncoding = (
  trace: StoreTraceWire,
): { traceHex: string; traceHash: string } => {
  const digest = (value: unknown): Uint8Array =>
    rawHex(hashBytes(utf8(JSON.stringify(canonicalJsonValue(value)))));
  const bytes = new Uint8Array([
    ...utf8("convex-crdt/hosted-store-trace/v1\0"),
    ...digest(trace.result),
    ...digest(trace.accesses),
    ...digest(trace.meters),
  ]);
  return { traceHex: Buffer.from(bytes).toString("hex"), traceHash: hashBytes(bytes) };
};

export const deriveNodeTraceEncoding = (
  trace: NodeAcceptanceTrace,
): { traceHex: string; traceHash: string } => {
  const digest = (value: unknown): Uint8Array =>
    rawHex(hashBytes(utf8(JSON.stringify(canonicalJsonValue(value)))));
  const bytes = new Uint8Array([
    ...utf8("convex-crdt/hosted-node-trace/v1\0"),
    ...digest(trace.operations),
    ...digest(trace.accesses),
    ...digest(trace.meters),
    ...digest(trace.finalNodes),
  ]);
  return { traceHex: Buffer.from(bytes).toString("hex"), traceHash: hashBytes(bytes) };
};

export const deriveFeedTraceEncoding = (
  traces: readonly LogicalTrace[],
): { traceHex: string; traceHash: string } => {
  const bytes = new Uint8Array([
    ...utf8("convex-crdt/hosted-feed-trace/v1\0"),
    ...rawHex(hashBytes(utf8(JSON.stringify(canonicalJsonValue(traces))))),
  ]);
  return { traceHex: Buffer.from(bytes).toString("hex"), traceHash: hashBytes(bytes) };
};

export const deriveLayoutTraceEncoding = (
  trace: LayoutAcceptanceTrace,
): { traceHex: string; traceHash: string } => {
  const digest = rawHex(hashBytes(utf8(JSON.stringify(canonicalJsonValue(trace.measurements)))));
  const bytes = new Uint8Array([
    ...utf8("convex-crdt/hosted-layout-measurement-trace/v1\0"),
    ...digest,
  ]);
  return { traceHex: Buffer.from(bytes).toString("hex"), traceHash: hashBytes(bytes) };
};

export function parseNativeComponentFixture(value: unknown): NativeComponentFixture {
  const input = record(value, "fixture");
  exact(
    input,
    [
      "format",
      "status",
      "proof",
      "limits",
      "vectors",
      "feedCases",
      "nodeCases",
      "storeCases",
      "commitTsWitness",
      "receiptProof",
      "occCases",
      "fullFoldBase",
      "pageCodec",
      "orderTopology",
      "textMarkIndex",
      "valueAndFamilyCodec",
      "schema",
      "layoutMeasurements",
    ],
    "fixture",
  );
  if (input.format !== "convex-crdt-native-component/v1")
    throw new TypeError("fixture.format is unsupported");
  if (input.status !== "reference-contract") throw new TypeError("fixture.status is unsupported");
  if (input.proof !== "test-only-not-real-convex")
    throw new TypeError("fixture.proof is unsupported");
  const limits = record(input.limits, "fixture.limits");
  exact(limits, ["receiptEntries"], "fixture.limits");
  return {
    format: input.format,
    status: input.status,
    proof: input.proof,
    limits: {
      receiptEntries: integer(limits.receiptEntries, "fixture.limits.receiptEntries", true),
    },
    vectors: parseVectors(input.vectors, "fixture.vectors"),
    feedCases: list(input.feedCases, "fixture.feedCases", (item, path) => {
      const parsed = record(item, path);
      exact(
        parsed,
        ["name", "lineage", "fieldLineage", "epoch", "operations", "expected"],
        path,
      );
      const expected = record(parsed.expected, `${path}.expected`);
      exact(expected, ["traceHash"], `${path}.expected`);
      return {
        name: string(parsed.name, `${path}.name`),
        lineage: string(parsed.lineage, `${path}.lineage`),
        fieldLineage: fieldLineage(parsed.fieldLineage, `${path}.fieldLineage`),
        epoch: decimal(parsed.epoch, U64_MAX, `${path}.epoch`),
        operations: list(parsed.operations, `${path}.operations`, parseFeedOperation),
        expected: { traceHash: fixedHex(expected.traceHash, 32, `${path}.expected.traceHash`) },
      };
    }),
    nodeCases: list(input.nodeCases, "fixture.nodeCases", parseNodeCase),
    storeCases: list(input.storeCases, "fixture.storeCases", parseStoreCase),
    commitTsWitness: input.commitTsWitness,
    receiptProof: input.receiptProof,
    occCases: input.occCases,
    fullFoldBase: input.fullFoldBase,
    pageCodec: input.pageCodec,
    orderTopology: input.orderTopology,
    textMarkIndex: input.textMarkIndex,
    valueAndFamilyCodec: input.valueAndFamilyCodec,
    schema: input.schema,
    layoutMeasurements: parseLayoutMeasurements(
      input.layoutMeasurements,
      "fixture.layoutMeasurements",
    ),
  };
}

type Admission = Extract<FeedOperation, { type: "beginAdmission" }> & {
  creationTime: number;
  baseContext: Set<string>;
  baseState: Set<string>;
};

type FeedEntry = {
  storageId: string;
  bundle: string;
  creationTime: number;
  committedAt: string;
  members: FeedMember[];
  capsuleDigests: string[];
  digest: string;
};

type Replica = {
  prefix: FeedPrefix;
  confirmedContext: Set<string>;
  confirmedState: Set<string>;
  workingContext: Set<string>;
  workingState: Set<string>;
  ahead: Set<string>;
};

type PullPage = {
  replica: string;
  from: FeedPrefix;
  entries: FeedEntry[];
  upperCommitTs: string | null;
  claimedDigest: string;
};

const entryCapsuleDigest = (member: FeedMember): string =>
  hashBytes(
    utf8("convex-crdt-test/capsule/v1\0"),
    labelRaw("convex-crdt-test/group-label/v1\0", member.id, 24),
    Uint8Array.of(member.effect === "value" ? 1 : 0),
  );

const entryDigest = (
  lineage: FieldLineage,
  epoch: string,
  entry: Omit<FeedEntry, "digest">,
): string =>
  hashBytes(
    utf8("convex-crdt/feed-entry/v1\0"),
    scopeBytes(lineage, epoch),
    i64(BigInt(entry.committedAt)),
    labelRaw("convex-crdt-test/outer-owner-label/v1\0", entry.bundle, 32),
    u16(entry.members.length),
    ...entry.members.flatMap((member, index) => [
      labelRaw("convex-crdt-test/group-label/v1\0", member.id, 24),
      Uint8Array.of(DURABLE_SETTLEMENT_TAG[member.disposition as DurableSettlementDisposition]),
      rawHex(entry.capsuleDigests[index]!),
    ]),
  );

export const deriveGenesisPrefix = (lineage: FieldLineage, epoch: string): FeedPrefix => {
  const context = new Set<string>();
  const state = new Set<string>();
  const stateNode = stateRef(lineage, epoch, state, "state");
  return {
    lineage,
    epoch,
    throughCommitTs: null,
    entryCount: "0",
    prefixDigest: hashBytes(
      utf8("convex-crdt/feed-prefix/genesis/v1\0"),
      scopeBytes(lineage, epoch),
    ),
    contextRoot: contextRoot(lineage, epoch, context),
    stateRoot: stateNode,
    pageDirectoryRoot: stateRef(lineage, epoch, state, "directory"),
    orderDirectoryRoot: orderDirectoryRef(lineage, epoch, new Set()),
  };
};

const foldPrefix = (
  base: FeedPrefix,
  context: Set<string>,
  state: Set<string>,
  entries: readonly FeedEntry[],
): FeedPrefix => {
  let digest = base.prefixDigest;
  let through = base.throughCommitTs;
  for (const entry of entries) {
    if (through !== null && BigInt(entry.committedAt) <= BigInt(through))
      throw new Error("feed range is not strictly commit ordered");
    digest = hashBytes(
      utf8("convex-crdt/feed-prefix/step/v1\0"),
      rawHex(digest),
      rawHex(entry.digest),
    );
    through = entry.committedAt;
    for (const member of entry.members) {
      if (member.disposition !== "applied") continue;
      context.add(member.id);
      if (member.effect === "value") state.add(member.id);
    }
  }
  const stateNode = stateRef(base.lineage, base.epoch, state, "state");
  return {
    lineage: base.lineage,
    epoch: base.epoch,
    throughCommitTs: through,
    entryCount: (BigInt(base.entryCount) + BigInt(entries.length)).toString(10),
    prefixDigest: digest,
    contextRoot: contextRoot(base.lineage, base.epoch, context),
    stateRoot: stateNode,
    pageDirectoryRoot: stateRef(base.lineage, base.epoch, state, "directory"),
    orderDirectoryRoot: orderDirectoryRef(base.lineage, base.epoch, state),
  };
};

export class NativeFeedSubject {
  readonly traces: LogicalTrace[] = [];
  readonly feed: FeedEntry[] = [];
  readonly checkpoints = new Map<string, FeedPrefix>();
  readonly contextPublications = new Map<string, { contextRoot: string; stateRoot: NodeRef }>();
  private readonly admissions = new Map<string, Admission>();
  private readonly replicas = new Map<string, Replica>();
  private readonly pages = new Map<string, PullPage>();
  private creationClock = 0;
  private commitClock = 0n;

  constructor(
    readonly testCase: FeedCase,
    private readonly receiptLimit: number,
  ) {}

  run(): void {
    for (const operation of this.testCase.operations) this.execute(operation);
  }

  replica(name: string): Replica {
    let replica = this.replicas.get(name);
    if (!replica) {
      const prefix = deriveGenesisPrefix(this.testCase.fieldLineage, this.testCase.epoch);
      replica = {
        prefix,
        confirmedContext: new Set(),
        confirmedState: new Set(),
        workingContext: new Set(),
        workingState: new Set(),
        ahead: new Set(),
      };
      this.replicas.set(name, replica);
    }
    return replica;
  }

  snapshotReplica(name: string): { prefix: FeedPrefix; ahead: string[] } {
    const replica = this.replica(name);
    return {
      prefix: structuredClone(replica.prefix),
      ahead: [...replica.ahead].sort(compareUtf8),
    };
  }

  private execute(operation: FeedOperation): void {
    switch (operation.type) {
      case "beginAdmission":
        this.begin(operation);
        break;
      case "commitAdmission":
        this.commit(operation.tx);
        break;
      case "abortAdmission":
        if (!this.admissions.delete(operation.tx))
          throw new Error(`unknown admission ${operation.tx}`);
        this.trace(operation.type, "privateAbort", [], [], { tx: operation.tx });
        break;
      case "pull":
        this.pull(operation);
        break;
      case "receipt":
        this.receipt(operation);
        break;
      case "dropPage":
        this.pages.delete(operation.page);
        this.trace(operation.type, "dropped", [], [], { page: operation.page });
        break;
      case "reopen":
        this.trace(operation.type, "reopened", [`replica:${operation.replica}`], [], {});
        break;
      case "checkpoint":
        this.checkpoint(operation);
        break;
      case "resumeFromContext": {
        // The publication's own roots are reported here, which is the only place they are read.
        // A publication proves an author base and is never a resume base (law:crdt-feed-order), so
        // naming what it published is what makes the refusal legible — and it puts the roots under
        // the trace hash, where a wrong derivation shows up instead of being computed and dropped.
        const publication = this.contextPublications.get(operation.group);
        this.trace(
          operation.type,
          publication === undefined ? "unknownContext" : "invalidResumeBase",
          [`contextPublication:${operation.group}`],
          [],
          publication === undefined
            ? {}
            : { contextRoot: publication.contextRoot, stateRoot: publication.stateRoot },
        );
        break;
      }
      case "hostedRead":
        this.hostedRead(operation);
        break;
    }
  }

  private begin(operation: Extract<FeedOperation, { type: "beginAdmission" }>): void {
    if (this.admissions.has(operation.tx)) throw new Error(`duplicate transaction ${operation.tx}`);
    const replica = this.replica(operation.replica);
    this.creationClock += 1;
    this.admissions.set(operation.tx, {
      ...operation,
      creationTime: this.creationClock,
      baseContext: new Set(replica.workingContext),
      baseState: new Set(replica.workingState),
    });
    this.trace(
      operation.type,
      "started",
      [`field:${this.testCase.lineage}`, `actor:${operation.actor}`],
      [],
      { creationTime: this.creationClock },
    );
  }

  private commit(tx: string): void {
    const admission = this.admissions.get(tx);
    if (!admission) throw new Error(`unknown admission ${tx}`);
    this.admissions.delete(tx);
    const terminalMembers = admission.members.filter(
      (member) => member.disposition !== "duplicate",
    );
    if (terminalMembers.length === 0) {
      this.trace(
        "commitAdmission",
        "allExisting",
        [`group:${admission.members[0]?.id ?? "none"}`],
        [],
        {
          tx,
        },
      );
      return;
    }
    this.commitClock += 1n;
    const capsuleDigests = terminalMembers.map(entryCapsuleDigest);
    const withoutDigest = {
      storageId: `physical-feed:${this.commitClock}:${admission.bundle}`,
      bundle: admission.bundle,
      creationTime: admission.creationTime,
      committedAt: this.commitClock.toString(10),
      members: structuredClone(terminalMembers),
      capsuleDigests,
    };
    const entry: FeedEntry = {
      ...withoutDigest,
      digest: entryDigest(this.testCase.fieldLineage, this.testCase.epoch, withoutDigest),
    };
    this.feed.push(entry);
    const replica = this.replica(admission.replica);
    const publishedContext = new Set(admission.baseContext);
    const publishedState = new Set(admission.baseState);
    for (const member of terminalMembers) {
      if (member.disposition !== "applied") continue;
      publishedContext.add(member.id);
      replica.workingContext.add(member.id);
      replica.ahead.add(member.id);
      if (member.effect === "value") {
        publishedState.add(member.id);
        replica.workingState.add(member.id);
      }
      this.contextPublications.set(member.id, {
        contextRoot: contextRoot(this.testCase.fieldLineage, this.testCase.epoch, publishedContext),
        stateRoot: stateRef(
          this.testCase.fieldLineage,
          this.testCase.epoch,
          publishedState,
          "state",
        ),
      });
    }
    this.trace(
      "commitAdmission",
      "committed",
      [`field:${this.testCase.lineage}`, `actor:${admission.actor}`],
      [
        `actorGuard:${admission.actor}`,
        `replica:${admission.replica}`,
        `feed:${entry.committedAt}`,
        ...terminalMembers.map((member) => `group:${member.id}`),
      ],
      {
        creationTime: entry.creationTime,
        committedAt: entry.committedAt,
        logicalEntryDigest: entry.digest,
        physicalStorageId: entry.storageId,
      },
    );
  }

  private pull(operation: Extract<FeedOperation, { type: "pull" }>): void {
    if (operation.limit > this.receiptLimit) throw new Error("pull exceeds fixture receipt limit");
    const replica = this.replica(operation.replica);
    const entries = this.feed
      .filter((entry) => BigInt(entry.committedAt) > commitValue(replica.prefix.throughCommitTs))
      .slice(0, operation.limit);
    const upperCommitTs = entries.at(-1)?.committedAt ?? replica.prefix.throughCommitTs;
    const claimedDigest = hash(
      "convex-crdt-test/pull-page/v1\0",
      entries.map((entry) => entry.digest).join("\0"),
    );
    this.pages.set(operation.page, {
      replica: operation.replica,
      from: structuredClone(replica.prefix),
      entries: structuredClone(entries),
      upperCommitTs,
      claimedDigest,
    });
    this.trace(
      operation.type,
      entries.length === 0 ? "empty" : "page",
      [`replica:${operation.replica}`, `feedRange:>${replica.prefix.throughCommitTs}`],
      [],
      { page: operation.page, entries: entries.map((entry) => entry.digest), upperCommitTs },
    );
  }

  private receipt(operation: Extract<FeedOperation, { type: "receipt" }>): void {
    const page = this.pages.get(operation.page);
    if (!page) throw new Error(`unknown pull page ${operation.page}`);
    const replica = this.replica(operation.replica);
    if (page.replica !== operation.replica) throw new Error("pull page belongs to another replica");
    const expectedResult = foldPrefix(
      structuredClone(page.from),
      expectedContextFromPrefix(page.from, this.feed),
      expectedStateFromPrefix(page.from, this.feed),
      page.entries,
    );
    if (
      replica.prefix.entryCount === expectedResult.entryCount &&
      replica.prefix.prefixDigest === expectedResult.prefixDigest
    ) {
      this.trace(operation.type, "duplicate", [`replica:${operation.replica}`], [], {
        page: operation.page,
      });
      return;
    }
    if (
      replica.prefix.entryCount !== page.from.entryCount ||
      replica.prefix.prefixDigest !== page.from.prefixDigest
    ) {
      this.trace(operation.type, "stale", [`replica:${operation.replica}`], [], {
        page: operation.page,
      });
      return;
    }

    let claimedEntries = structuredClone(page.entries);
    let claimedCount = claimedEntries.length;
    let claimedDigest = page.claimedDigest;
    if (operation.tamper === "skipFirst") claimedEntries = claimedEntries.slice(1);
    if (operation.tamper === "reorder") claimedEntries.reverse();
    if (operation.tamper === "count") claimedCount += 1;
    if (operation.tamper === "digest") claimedDigest = `${claimedDigest.slice(0, -1)}0`;
    if (operation.tamper === "capsule" && claimedEntries[0]?.capsuleDigests[0])
      claimedEntries[0].capsuleDigests[0] = `${claimedEntries[0].capsuleDigests[0].slice(0, -1)}0`;
    // A claim that simply omits a member's capsule digest rather than altering one: the digests it
    // keeps still match, so only comparing against the server's own list length refuses it.
    if (operation.tamper === "dropCapsule" && claimedEntries[0])
      claimedEntries[0].capsuleDigests = claimedEntries[0].capsuleDigests.slice(0, -1);

    const serverEntries = this.feed
      .filter(
        (entry) =>
          BigInt(entry.committedAt) > commitValue(replica.prefix.throughCommitTs) &&
          BigInt(entry.committedAt) <= commitValue(page.upperCommitTs),
      )
      .slice(0, claimedEntries.length);
    const derivedClaimDigest = hash(
      "convex-crdt-test/pull-page/v1\0",
      claimedEntries.map((entry) => entry.digest).join("\0"),
    );
    const valid =
      claimedCount === claimedEntries.length &&
      claimedCount <= this.receiptLimit &&
      claimedDigest === derivedClaimDigest &&
      serverEntries.length === claimedEntries.length &&
      serverEntries.every(
        (entry, index) =>
          entry.digest === claimedEntries[index]?.digest &&
          entry.capsuleDigests.every(
            (digest, memberIndex) => digest === claimedEntries[index]?.capsuleDigests[memberIndex],
          ),
      );
    if (!valid) {
      this.trace(
        operation.type,
        "tampered",
        [`replica:${operation.replica}`, `feedRange:>${replica.prefix.throughCommitTs}`],
        [],
        { tamper: operation.tamper },
      );
      return;
    }

    replica.prefix = foldPrefix(
      replica.prefix,
      replica.confirmedContext,
      replica.confirmedState,
      serverEntries,
    );
    for (const entry of serverEntries) {
      for (const member of entry.members) {
        if (member.disposition !== "applied") continue;
        replica.workingContext.add(member.id);
        if (member.effect === "value") replica.workingState.add(member.id);
        replica.ahead.delete(member.id);
      }
    }
    this.trace(
      operation.type,
      "advanced",
      [`replica:${operation.replica}`, `feedRange:<=${page.upperCommitTs}`],
      [`replica:${operation.replica}`],
      {
        throughCommitTs: replica.prefix.throughCommitTs,
        entryCount: replica.prefix.entryCount,
        prefixDigest: replica.prefix.prefixDigest,
        contextRoot: replica.prefix.contextRoot,
        stateRoot: replica.prefix.stateRoot,
        ahead: [...replica.ahead].sort(compareUtf8),
      },
    );
  }

  private checkpoint(operation: Extract<FeedOperation, { type: "checkpoint" }>): void {
    const replica = this.replica(operation.replica);
    const rootsMatch =
      replica.prefix.contextRoot ===
        contextRoot(this.testCase.fieldLineage, this.testCase.epoch, replica.workingContext) &&
      sameNodeRef(
        replica.prefix.stateRoot,
        stateRef(this.testCase.fieldLineage, this.testCase.epoch, replica.workingState, "state"),
      );
    if (replica.ahead.size !== 0 || !rootsMatch) {
      this.trace(operation.type, "blockedAhead", [`replica:${operation.replica}`], [], {
        ahead: [...replica.ahead].sort(compareUtf8),
      });
      return;
    }
    this.checkpoints.set(operation.checkpoint, structuredClone(replica.prefix));
    this.trace(
      operation.type,
      "published",
      [`replica:${operation.replica}`],
      [`checkpoint:${operation.checkpoint}`],
      { entryCount: replica.prefix.entryCount },
    );
  }

  private hostedRead(operation: Extract<FeedOperation, { type: "hostedRead" }>): void {
    const bases = [...this.replicas.values()].map((replica) => replica.prefix);
    bases.push(...this.checkpoints.values());
    const base =
      bases.sort((left, right) =>
        BigInt(left.entryCount) < BigInt(right.entryCount) ? 1 : -1,
      )[0] ?? deriveGenesisPrefix(this.testCase.fieldLineage, this.testCase.epoch);
    const upper = this.feed.at(-1)?.committedAt ?? null;
    const tail = this.feed.filter(
      (entry) =>
        BigInt(entry.committedAt) > commitValue(base.throughCommitTs) &&
        BigInt(entry.committedAt) <= commitValue(upper),
    );
    const current = tail.length <= operation.bound;
    this.trace(
      operation.type,
      current ? "current" : "catchUp",
      [`feedRange:>${base.throughCommitTs}<=${upper}`],
      [],
      {
        read: operation.read,
        baseCount: base.entryCount,
        upperCommitTs: upper,
        folded: current ? tail.length : 0,
      },
    );
  }

  private trace(
    operation: string,
    outcome: string,
    reads: string[],
    writes: string[],
    facts: Record<string, unknown>,
  ): void {
    this.traces.push({ operation, outcome, reads, writes, facts });
  }
}

const expectedContextFromPrefix = (
  prefix: FeedPrefix,
  feed: readonly FeedEntry[],
): Set<string> => {
  const result = new Set<string>();
  for (const entry of feed) {
    if (BigInt(entry.committedAt) > commitValue(prefix.throughCommitTs)) break;
    for (const member of entry.members) if (member.disposition === "applied") result.add(member.id);
  }
  return result;
};

const expectedStateFromPrefix = (prefix: FeedPrefix, feed: readonly FeedEntry[]): Set<string> => {
  const result = new Set<string>();
  for (const entry of feed) {
    if (BigInt(entry.committedAt) > commitValue(prefix.throughCommitTs)) break;
    for (const member of entry.members)
      if (member.disposition === "applied" && member.effect === "value") result.add(member.id);
  }
  return result;
};

type PhysicalNode = {
  id: string;
  ref: NodeRef;
  bytesHex: string;
  created: number;
  version: number;
};

type RootRecord = { ref: NodeRef; hint: string | null };
type StagedNode = Omit<PhysicalNode, "created" | "version">;
type Push = {
  exactRetry: boolean;
  checkpointSuperseded: boolean;
  reads: Map<string, number>;
  staged: StagedNode[];
};

export class NativeNodeSubject {
  readonly traces: LogicalTrace[] = [];
  readonly accesses: NodeAccess[] = [];
  readonly nodes = new Map<string, PhysicalNode>();
  readonly roots = new Map<string, RootRecord>();
  private readonly pushes = new Map<string, Push>();
  private clock = 0;

  constructor(
    readonly testCase: NodeCase,
    private readonly mutant?: NodeMutant,
  ) {}

  run(): void {
    for (const operation of this.testCase.operations) this.execute(operation);
  }

  private execute(operation: NodeOperation): void {
    switch (operation.type) {
      case "beginPush":
        this.pushes.set(operation.tx, {
          exactRetry: operation.exactRetry,
          checkpointSuperseded: operation.checkpointSuperseded,
          reads: new Map(),
          staged: [],
        });
        this.trace(operation.type, "started", [], [], { tx: operation.tx });
        break;
      case "createNode": {
        const push = this.push(operation.tx);
        if (push.exactRetry) throw new Error("exact retry cannot create native nodes");
        push.staged.push({
          id: operation.id,
          ref: deriveNodeRef(operation.family, operation.codec, operation.bytesHex),
          bytesHex: operation.bytesHex,
        });
        this.trace(operation.type, "staged", [], [], { id: operation.id });
        break;
      }
      case "readNode": {
        const push = this.push(operation.tx);
        const node = this.nodes.get(operation.id);
        if (!node) throw new Error(`missing physical node ${operation.id}`);
        push.reads.set(operation.id, node.version);
        this.trace(operation.type, "read", [`node:${operation.id}`], [], {});
        break;
      }
      case "commitPush":
        this.commitPush(operation.tx);
        break;
      case "publishRoot": {
        const node = this.nodes.get(operation.node);
        if (!node) throw new Error(`missing physical node ${operation.node}`);
        this.roots.set(operation.root, { ref: structuredClone(node.ref), hint: operation.hint });
        this.trace(
          operation.type,
          "published",
          [`node:${operation.node}`],
          [`root:${operation.root}`],
          {
            ref: structuredClone(node.ref),
            hint: operation.hint,
          },
        );
        break;
      }
      case "readRoot":
        this.readRoot(operation.root);
        break;
      case "corruptPhysical": {
        const node = this.nodes.get(operation.id);
        if (!node) throw new Error(`missing physical node ${operation.id}`);
        node.bytesHex = operation.bytesHex;
        node.version += 1;
        this.trace(
          operation.type,
          "corrupted",
          [`node:${operation.id}`],
          [`node:${operation.id}`],
          {},
        );
        break;
      }
    }
  }

  private push(tx: string): Push {
    const push = this.pushes.get(tx);
    if (!push) throw new Error(`unknown push ${tx}`);
    return push;
  }

  private commitPush(tx: string): void {
    const push = this.push(tx);
    this.pushes.delete(tx);
    if (push.exactRetry) {
      this.trace("commitPush", "exactRetry", [], [], { tx });
      return;
    }
    const stale = [...push.reads].some(([id, version]) => this.nodes.get(id)?.version !== version);
    if (stale) {
      this.trace(
        "commitPush",
        "occRetry",
        [...push.reads.keys()].map((id) => `node:${id}`),
        [],
        {
          tx,
        },
      );
      return;
    }
    const writes: string[] = [];
    for (const staged of push.staged) {
      if (this.nodes.has(staged.id)) throw new Error(`duplicate physical id ${staged.id}`);
      this.clock += 1;
      this.nodes.set(staged.id, { ...staged, created: this.clock, version: 1 });
      writes.push(`node:${staged.id}`);
    }
    if (push.checkpointSuperseded) {
      writes.push("checkpoint:superseded");
      this.trace(
        "commitPush",
        "checkpointFold",
        [...push.reads.keys()].map((id) => `node:${id}`),
        writes,
        {
          tx,
        },
      );
      return;
    }
    const observed = [...push.reads.keys()]
      .map((id) => this.nodes.get(id))
      .filter((node): node is PhysicalNode => node !== undefined);
    const groups = new Map<string, PhysicalNode[]>();
    for (const node of observed) {
      const verified = deriveNodeRef(node.ref.family, node.ref.codec, node.bytesHex);
      if (!sameNodeRef(node.ref, verified)) throw new Error("node bytes violate their NodeRef");
      const key = `${node.ref.family}\0${node.ref.codec}\0${node.ref.canonicalLength}\0${node.ref.rootHash}`;
      const group = groups.get(key) ?? [];
      group.push(node);
      groups.set(key, group);
    }
    const duplicates = [...groups.values()].find((group) => group.length >= 2);
    const deleted: string[] = [];
    if (duplicates) {
      const bytes = new Set(duplicates.map((node) => node.bytesHex));
      if (bytes.size !== 1) throw new Error("equal NodeRef rows carry unequal canonical bytes");
      const ordered = duplicates.toSorted((left, right) => left.created - right.created);
      const candidates = this.mutant === "doubleDelete" ? ordered.slice(1) : ordered.slice(-1);
      for (const candidate of candidates) {
        if (ordered.length - deleted.length <= 1) break;
        this.nodes.delete(candidate.id);
        deleted.push(candidate.id);
        writes.push(`deleteNode:${candidate.id}`);
      }
      for (const node of ordered.filter((node) => !deleted.includes(node.id))) node.version += 1;
    } else if (this.mutant === "deleteLast" && observed.length === 1) {
      const candidate = observed[0]!;
      this.nodes.delete(candidate.id);
      deleted.push(candidate.id);
      writes.push(`deleteNode:${candidate.id}`);
    }
    this.trace(
      "commitPush",
      deleted.length > 0 ? "nodeFold" : "committed",
      [...push.reads.keys()].map((id) => `node:${id}`),
      writes,
      { tx, deleted: deleted.length === 0 ? null : deleted },
    );
  }

  private readRoot(name: string): void {
    const root = this.roots.get(name);
    if (!root) throw new Error(`unknown root ${name}`);
    if (root.hint) {
      const hinted = this.nodes.get(root.hint);
      this.accesses.push({
        kind: "point",
        purpose: "physicalHint",
        index: "by_id",
        unique: true,
        take: 1,
        returnedIds: hinted ? [hinted.id] : [],
        documentsRead: hinted ? 1 : 0,
      });
      if (hinted) {
        const verified = deriveNodeRef(hinted.ref.family, hinted.ref.codec, hinted.bytesHex);
        if (!sameNodeRef(hinted.ref, verified)) {
          this.trace("readRoot", "invariantFailure", [`node:${root.hint}`], [], { root: name });
          return;
        }
        if (sameNodeRef(hinted.ref, root.ref)) {
          this.trace("readRoot", "hint", [`node:${root.hint}`], [], {
            root: name,
            physical: hinted.id,
            ref: structuredClone(root.ref),
          });
          return;
        }
      }
    }
    const candidates = [...this.nodes.values()].filter((node) => sameNodeRef(node.ref, root.ref));
    const indexRead = `nodeRef:${root.ref.family}:${root.ref.codec}:${root.ref.canonicalLength}:${root.ref.rootHash}`;
    const inspected: PhysicalNode[] = [];
    let candidate: PhysicalNode | undefined;
    for (const current of candidates) {
      inspected.push(current);
      candidate = current;
      const verified = deriveNodeRef(current.ref.family, current.ref.codec, current.bytesHex);
      if (this.mutant !== "scanPastCorrupt" || sameNodeRef(current.ref, verified)) break;
    }
    this.accesses.push({
      kind: "range",
      purpose: "completeNodeRef",
      index: "by_family_codec_length_hash",
      unique: this.mutant === "uniqueIndex",
      take: this.mutant === "scanPastCorrupt" ? Math.max(1, candidates.length) : 1,
      returnedIds: inspected.map((node) => node.id),
      documentsRead: inspected.length,
    });
    if (candidate) {
      const verified = deriveNodeRef(candidate.ref.family, candidate.ref.codec, candidate.bytesHex);
      if (!sameNodeRef(candidate.ref, verified)) {
        this.trace("readRoot", "invariantFailure", [indexRead], [], { root: name });
        return;
      }
      this.trace("readRoot", "fallback", [indexRead], [], {
        root: name,
        physical: candidate.id,
        ref: structuredClone(root.ref),
      });
      return;
    }
    this.trace("readRoot", "missing", [indexRead], [], { root: name });
  }

  acceptanceTrace(): NodeAcceptanceTrace {
    const writes = this.traces.flatMap((trace) => trace.writes);
    return {
      operations: structuredClone(this.traces),
      accesses: structuredClone(this.accesses),
      meters: {
        pointLookups: this.accesses.filter((access) => access.kind === "point").length,
        indexedRangeLookups: this.accesses.filter((access) => access.kind === "range").length,
        documentsRead: this.accesses.reduce((total, access) => total + access.documentsRead, 0),
        nodesWritten: writes.filter((write) => write.startsWith("node:")).length,
        nodesDeleted: writes.filter((write) => write.startsWith("deleteNode:")).length,
        checkpointsDeleted: writes.filter((write) => write === "checkpoint:superseded").length,
      },
      finalNodes: [...this.nodes.keys()].sort(),
    };
  }

  private trace(
    operation: string,
    outcome: string,
    reads: string[],
    writes: string[],
    facts: Record<string, unknown>,
  ): void {
    this.traces.push({ operation, outcome, reads, writes, facts });
  }
}

export const executeNodeCase = (testCase: NodeCase, mutant?: NodeMutant): NodeAcceptanceTrace => {
  const subject = new NativeNodeSubject(testCase, mutant);
  subject.run();
  return subject.acceptanceTrace();
};

export type NativeSchemaMutant =
  | "int64Narrowing"
  | "uniqueNodeHash"
  | "creationTimeWatermark"
  | "cursorWatermark"
  | "sourceBodyTable"
  | "sharedHead"
  | "missingTombstone"
  | "missingOuterOwner"
  | "callerAuthority"
  | "physicalCanonicalRef"
  | "crossEpochActorGuard"
  | "skippedAdmissionRefinement"
  | "uncheckedLineageCollision"
  | "conflatedGroupLengthCap"
  | "physicalCorrelationHints"
  | "contextPublicationStatePins"
  | "ownerlessNodeVersions"
  | "missingRootPinCut"
  | "intermediateMemberVersions"
  | "missingRootPinLifecycle"
  | "crossLineageRefOwnership";

export type NativeRestoreMutant =
  | "missingRestoredCheckpoint"
  | "revisionDependentSelection"
  | "semanticDigestPin"
  | "missingReusedRootPin"
  | "missingSettlementRootPin"
  | "duplicateRootRolePin"
  | "missingRetentionCut";

type NativeSchemaNodeRef = {
  family: number;
  codec: number;
  canonicalLength: number;
  rootHash: string;
};

type NativeSchemaField = [name: string, validator: string];
type NativeSchemaIndex = { name: string; fields: string[]; unique: false };
type NativeSchemaTable = {
  name: string;
  fields: NativeSchemaField[];
  indexes: NativeSchemaIndex[];
};
export type NativeSchemaFixture = {
  format: "convex-crdt-native-schema/v1";
  status: "normative-reference-contract";
  validators: Record<string, string>;
  storageValidatorProjection: Record<string, string>;
  tables: NativeSchemaTable[];
  restoreSurvivalCase: {
    lineageKey: string;
    restoredEpoch: string;
    fieldId: string;
    removedRevisionOwnerId: string;
    revisionFields: { revId: string }[];
    sourceRoots: Record<
      "clockRoot" | "stateRoot" | "pageDirectoryRoot" | "orderDirectoryRoot" | "settlementRoot",
      NativeSchemaNodeRef
    >;
    checkpoints: {
      lineageKey: string;
      epoch: string;
      baseKind: "restored";
      throughCommitTs: null;
      entryCount: string;
      semanticRootHash: string;
      roots: Record<
        "clockRoot" | "stateRoot" | "pageDirectoryRoot" | "orderDirectoryRoot" | "settlementRoot",
        NativeSchemaNodeRef
      >;
    }[];
    pins: {
      kind: "revision" | "activeOrigin";
      ownerId: string;
      ownerEpoch: string;
      throughCommitTs: string | null;
      lifecycle: { kind: "retained" } | { kind: "removing"; stack: unknown[] };
      rootLogicalNodeKey: string;
      root: NativeSchemaNodeRef;
    }[];
    mutants: { name: NativeRestoreMutant; expected: string }[];
    expected: {
      freshReplicaBaseFound: boolean;
      rootPinnedAfterRevisionRemoval: boolean;
      sourceRevisionRequired: boolean;
    };
  };
  expected: {
    tableCount: number;
    indexCount: number;
    storageSchemaHash: string;
    schemaHash: string;
  };
  mutants: { name: NativeSchemaMutant; expected: string }[];
};

const NATIVE_SCHEMA_TABLES = [
  "mutations",
  "replays",
  "crdtFields",
  "crdtLineageAliases",
  "crdtActorBindings",
  "crdtActorClocks",
  "crdtGroups",
  "crdtFeedEntries",
  "crdtContextPublications",
  "crdtNodes",
  "crdtReplicaFields",
  "crdtReplicaAhead",
  "crdtCheckpoints",
  "crdtRootPins",
  "revisionFields",
] as const;
const NATIVE_SCHEMA_VALIDATORS: Record<string, string> = {
  nodeRefV1:
    "object(family:int64(0,255),codec:int64(0,65535),canonicalLength:int64(0,4294967295),rootHash:hex64)",
  durableGroupRejection:
    "enum(staleEpoch|limitExceeded|dependencyRejected|dependencyExcluded|invalidGroup|bundleRejected)",
  feedMemberV1:
    "object(groupId:hex48,disposition:union(applied(groupKind:enum(ordinary|visibility))|rejected(code:durableGroupRejection)),capsuleRef:nodeRefV1)",
  feedPrefixV1:
    "object(throughCommitTs:optional(commitTs),entryCount:u64Hex16,prefixDigest:hex64,contextRootHash:hex64,stateRoot:nodeRefV1,pageDirectoryRoot:nodeRefV1,orderDirectoryRoot:nodeRefV1)",
  settledGroupOwnershipV1:
    "object(lineageKey:hex64,epoch:u64Hex16,groupId:hex48,groupFingerprint:hex64)",
  outerSettlementV1:
    "union(applied(result:any,crdt:array(settledGroupOwnershipV1))|conflict(error:any,crdt:array(settledGroupOwnershipV1))|rejected(error:any,crdt:array(settledGroupOwnershipV1))|rebase(error:any,crdt:array(settledGroupOwnershipV1)))",
  rootPinOwnerV1: "union(revision(ownerId:string)|activeOrigin(ownerId:id(crdtFields)))",
  physicalNodePresenceV1:
    "union(present(family:int64(0,255),codec:int64(0,65535),canonicalLength:int64(0,4294967295),rootHash:hex64,bytes:bytes)|tombstone)",
  rootPinLifecycleV1:
    "union(retained|removing(stack:boundedArray(1,528,object(logicalNodeKey:hex64,node:nodeRefV1,nextChild:int64(0,65535)))))",
  fieldLineagePreimageV1:
    "union(final(table:boundedString(1,128),hostedRowId:string,field:boundedString(1,1024))|provisional(digestHex:hex64))",
  canonicalGroupLengthV1: "u32(storage:v.int64,admissionMax:262144,overLimit:outerOnlyNoIdentity)",
};
const STORAGE_VALIDATOR_PROJECTION: Record<string, string> = {
  stringRefinement: "v.string()",
  int64Refinement: "v.int64()",
  u32Refinement: "v.int64()",
  arrayRefinement: "v.array(itemValidator)",
  optional: "v.optional(innerStorageValidator)",
  componentId: "v.id(componentTable)",
  commitTs: "v.commitTs()",
  bytes: "v.bytes()",
  number: "v.number()",
  union: "v.union(v.object(...))",
  enum: "v.union(v.literal(...))",
  named: "package-controlled-v.object-or-v.union",
};

const storageValidator = (admission: string): string => {
  if (
    admission === "string" ||
    admission === "u64Hex16" ||
    /^hex(?:16|32|48|64)$/.test(admission) ||
    admission.startsWith("boundedString(")
  )
    return "v.string()";
  if (admission === "number") return "v.number()";
  if (admission === "bytes") return "v.bytes()";
  if (admission === "commitTs") return "v.commitTs()";
  if (admission.startsWith("int64(")) return "v.int64()";
  if (admission === "canonicalGroupLengthV1") return "v.int64()";
  if (admission.startsWith("id(")) return `v.id(${admission.slice(3, -1)})`;
  if (admission.startsWith("optional("))
    return `v.optional(${storageValidator(admission.slice(9, -1))})`;
  if (admission.startsWith("boundedArray(")) {
    const item = admission.slice(admission.lastIndexOf(",") + 1, -1);
    return `v.array(${item})`;
  }
  if (admission.startsWith("enum(")) return "v.union(v.literal(...))";
  if (admission.startsWith("union(")) return "v.union(v.object(...))";
  return admission;
};

const schemaTable = (schema: NativeSchemaFixture, name: string): NativeSchemaTable => {
  const table = schema.tables.find((candidate) => candidate.name === name);
  if (!table) throw new TypeError(`missing-table:${name}`);
  return table;
};
const schemaField = (table: NativeSchemaTable, name: string): NativeSchemaField => {
  const field = table.fields.find(([candidate]) => candidate === name);
  if (!field) throw new TypeError(`missing-field:${table.name}.${name}`);
  return field;
};

const schemaHash = (schema: NativeSchemaFixture): string => {
  const lines = [
    ...Object.entries(schema.validators)
      .sort(([left], [right]) => compareUtf8(left, right))
      .map(([name, validator]) => `validator:${name}:${validator}`),
    ...Object.entries(schema.storageValidatorProjection)
      .sort(([left], [right]) => compareUtf8(left, right))
      .map(([name, validator]) => `storageProjection:${name}:${validator}`),
    ...schema.tables
      .map((table) => ({
        ...table,
        fields: [...table.fields].sort(([left], [right]) => compareUtf8(left, right)),
        indexes: [...table.indexes].sort((left, right) => compareUtf8(left.name, right.name)),
      }))
      .sort((left, right) => compareUtf8(left.name, right.name))
      .flatMap((table) => [
        `table:${table.name}`,
        ...table.fields.flatMap(([name, validator]) => [
          `storage:${name}:${storageValidator(validator)}`,
          `admission:${name}:${validator}`,
        ]),
        ...table.indexes.map(
          (index) => `index:${index.name}:${index.fields.join(",")}:${index.unique ? "1" : "0"}`,
        ),
      ]),
  ];
  const digest = createHash("sha256");
  digest.update("convex-crdt/native-schema/v1\0");
  digest.update(lines.join("\0"));
  return digest.digest("hex");
};

const storageSchemaHash = (schema: NativeSchemaFixture): string => {
  const lines = schema.tables
    .map((table) => ({
      ...table,
      fields: [...table.fields].sort(([left], [right]) => compareUtf8(left, right)),
      indexes: [...table.indexes].sort((left, right) => compareUtf8(left.name, right.name)),
    }))
    .sort((left, right) => compareUtf8(left.name, right.name))
    .flatMap((table) => [
      `table:${table.name}`,
      ...table.fields.map(([name, validator]) => `field:${name}:${storageValidator(validator)}`),
      ...table.indexes.map(
        (index) => `index:${index.name}:${index.fields.join(",")}:${index.unique ? "1" : "0"}`,
      ),
    ]);
  const digest = createHash("sha256");
  digest.update("convex-crdt/native-storage-schema/v1\0");
  digest.update(lines.join("\0"));
  return digest.digest("hex");
};

const mutateNativeSchema = (
  input: NativeSchemaFixture,
  mutant: NativeSchemaMutant,
): NativeSchemaFixture => {
  const schema = structuredClone(input);
  switch (mutant) {
    case "int64Narrowing":
      schemaField(schemaTable(schema, "crdtFields"), "activeEpoch")[1] = "int64";
      break;
    case "uniqueNodeHash":
      (schemaTable(schema, "crdtNodes").indexes[0] as { unique: boolean }).unique = true;
      break;
    case "creationTimeWatermark":
      schemaTable(schema, "crdtFeedEntries").indexes[0]!.fields[2] = "_creationTime";
      break;
    case "cursorWatermark":
      schemaTable(schema, "crdtFeedEntries").fields.push(["cursor", "string"]);
      break;
    case "sourceBodyTable":
      schema.tables.push({
        name: "crdtGroupBodies",
        fields: [["bytes", "bytes"]],
        indexes: [],
      });
      break;
    case "sharedHead":
      schemaTable(schema, "crdtFields").fields.push(["headRoot", "nodeRefV1"]);
      break;
    case "missingTombstone":
      schemaField(schemaTable(schema, "crdtLineageAliases"), "state")[1] =
        "mapped(targetLineageKey:hex64)";
      break;
    case "missingOuterOwner": {
      const fields = schemaTable(schema, "crdtGroups").fields;
      fields.splice(
        fields.findIndex(([name]) => name === "outerOwner"),
        1,
      );
      break;
    }
    case "callerAuthority":
      schemaTable(schema, "crdtReplicaFields").fields.push(["suppliedContextRoot", "hex64"]);
      break;
    case "physicalCanonicalRef":
      schemaField(schemaTable(schema, "crdtContextPublications"), "clockRoot")[1] = "id(crdtNodes)";
      break;
    case "crossEpochActorGuard": {
      const clocks = schemaTable(schema, "crdtActorClocks");
      clocks.fields.splice(
        clocks.fields.findIndex(([name]) => name === "epoch"),
        1,
      );
      clocks.indexes[0] = {
        name: "by_lineage_actor",
        fields: ["lineageKey", "actor"],
        unique: false,
      };
      break;
    }
    case "skippedAdmissionRefinement":
      schemaField(schemaTable(schema, "mutations"), "fingerprint")[1] = "string";
      break;
    case "uncheckedLineageCollision": {
      const aliases = schemaTable(schema, "crdtLineageAliases");
      aliases.fields = aliases.fields.filter(([name]) => name !== "preimage");
      break;
    }
    case "conflatedGroupLengthCap":
      schemaField(schemaTable(schema, "crdtGroups"), "canonicalGroupLength")[1] = "int64(0,262144)";
      break;
    case "physicalCorrelationHints":
      schemaTable(schema, "crdtGroups").fields.push(["feedEntryId", "id(crdtFeedEntries)"]);
      break;
    case "contextPublicationStatePins":
      schemaTable(schema, "crdtContextPublications").fields.push(["stateRoot", "nodeRefV1"]);
      break;
    case "ownerlessNodeVersions": {
      const nodes = schemaTable(schema, "crdtNodes");
      nodes.fields = [
        ["family", "int64(0,255)"],
        ["codec", "int64(0,65535)"],
        ["canonicalLength", "int64(0,4294967295)"],
        ["rootHash", "hex64"],
        ["bytes", "bytes"],
      ];
      nodes.indexes = [
        {
          name: "by_ref",
          fields: ["family", "codec", "canonicalLength", "rootHash"],
          unique: false,
        },
      ];
      break;
    }
    case "missingRootPinCut": {
      const pins = schemaTable(schema, "crdtRootPins");
      pins.fields = pins.fields.filter(([name]) => name !== "throughCommitTs");
      pins.indexes = pins.indexes.filter(({ name }) => name !== "by_cut");
      break;
    }
    case "intermediateMemberVersions": {
      const nodes = schemaTable(schema, "crdtNodes");
      nodes.fields.push(["fromMemberOrdinal", "int64(0,65535)"]);
      nodes.indexes
        .find(({ name }) => name === "by_logical_version")!
        .fields.push("fromMemberOrdinal");
      break;
    }
    case "missingRootPinLifecycle": {
      const pins = schemaTable(schema, "crdtRootPins");
      pins.fields = pins.fields.filter(([name]) => name !== "lifecycle");
      break;
    }
    case "crossLineageRefOwnership": {
      const byRef = schemaTable(schema, "crdtNodes").indexes.find(({ name }) => name === "by_ref")!;
      byRef.fields = byRef.fields.filter((field) => field !== "lineageKey");
      break;
    }
  }
  return schema;
};

const validateNativeSchema = (schema: NativeSchemaFixture): void => {
  if (JSON.stringify(schema.validators) !== JSON.stringify(NATIVE_SCHEMA_VALIDATORS))
    throw new TypeError("validator-domain-drift");
  if (
    JSON.stringify(schema.storageValidatorProjection) !==
    JSON.stringify(STORAGE_VALIDATOR_PROJECTION)
  )
    throw new TypeError("storage-validator-projection-drift");
  const tableNames = schema.tables.map(({ name }) => name);
  if (schema.tables.some(({ name }) => name === "crdtGroupBodies"))
    throw new TypeError("hosted-source-body-forbidden");
  if (
    tableNames.length !== NATIVE_SCHEMA_TABLES.length ||
    [...tableNames].sort().join("\0") !== [...NATIVE_SCHEMA_TABLES].sort().join("\0")
  )
    throw new TypeError("table-set-drift");
  if (schemaField(schemaTable(schema, "mutations"), "fingerprint")[1] !== "hex64")
    throw new TypeError("admission-refinement-required");
  if (
    schemaTable(schema, "crdtFields").fields.find(([name]) => name === "lineagePreimage")?.[1] !==
      "fieldLineagePreimageV1" ||
    schemaTable(schema, "crdtLineageAliases").fields.find(([name]) => name === "preimage")?.[1] !==
      "fieldLineagePreimageV1"
  )
    throw new TypeError("lineage-preimage-required");
  if (
    schemaField(schemaTable(schema, "crdtGroups"), "canonicalGroupLength")[1] !==
    "canonicalGroupLengthV1"
  )
    throw new TypeError("group-length-domain-conflated");
  for (const table of schema.tables) {
    if (new Set(table.fields.map(([name]) => name)).size !== table.fields.length)
      throw new TypeError(`duplicate-field:${table.name}`);
    if (new Set(table.indexes.map(({ name }) => name)).size !== table.indexes.length)
      throw new TypeError(`duplicate-index:${table.name}`);
    const rootFields = new Set(table.fields.map(([name]) => name));
    for (const index of table.indexes)
      for (const field of index.fields)
        if (!rootFields.has(field.split(".")[0]!) && !field.startsWith("_"))
          throw new TypeError(`unknown-index-field:${field}`);
  }
  for (const [table, field] of [
    ["crdtFields", "activeEpoch"],
    ["crdtActorClocks", "admittedCounter"],
    ["crdtActorClocks", "maximumHeight"],
    ["crdtGroups", "epoch"],
    ["crdtGroups", "counter"],
    ["crdtGroups", "causalHeight"],
    ["crdtFeedEntries", "epoch"],
    ["crdtReplicaFields", "epoch"],
    ["crdtCheckpoints", "epoch"],
    ["crdtCheckpoints", "entryCount"],
    ["revisionFields", "sourceEpoch"],
    ["revisionFields", "entryCount"],
  ] as const)
    if (schemaField(schemaTable(schema, table), field)[1] !== "u64Hex16")
      throw new TypeError("u64-domain-narrowed");
  const actorClocks = schemaTable(schema, "crdtActorClocks");
  if (
    !actorClocks.fields.some(([name, validator]) => name === "epoch" && validator === "u64Hex16") ||
    actorClocks.indexes[0]?.fields.join("\0") !== "lineageKey\0epoch\0actor"
  )
    throw new TypeError("actor-clock-must-be-causal-scope");
  const checkpoints = schemaTable(schema, "crdtCheckpoints");
  if (
    schemaField(checkpoints, "throughCommitTs")[1] !== "optional(commitTs)" ||
    schemaField(checkpoints, "baseKind")[1] !== "enum(genesis|confirmed|restored)"
  )
    throw new TypeError("null-through-restored-base-required");
  const rootPins = schemaTable(schema, "crdtRootPins");
  if (rootPins.fields.find(([name]) => name === "lifecycle")?.[1] !== "rootPinLifecycleV1")
    throw new TypeError("removal-lifecycle-required");
  if (
    schemaField(rootPins, "owner")[1] !== "rootPinOwnerV1" ||
    rootPins.fields.find(([name]) => name === "ownerEpoch")?.[1] !== "u64Hex16" ||
    rootPins.fields.find(([name]) => name === "throughCommitTs")?.[1] !== "optional(commitTs)" ||
    rootPins.fields.find(([name]) => name === "rootLogicalNodeKey")?.[1] !== "hex64" ||
    rootPins.indexes.find(({ name }) => name === "by_owner")?.fields.join("\0") !==
      "lineageKey\0ownerEpoch\0owner.kind\0owner.ownerId" ||
    rootPins.indexes.find(({ name }) => name === "by_cut")?.fields.join("\0") !==
      "lineageKey\0ownerEpoch\0throughCommitTs"
  )
    throw new TypeError("retention-cut-required");
  const nodes = schemaTable(schema, "crdtNodes");
  const byRef = nodes.indexes.find(({ name }) => name === "by_ref");
  if (!byRef || byRef.unique) throw new TypeError("node-index-must-be-nonunique");
  if (nodes.fields.some(([name]) => name.endsWith("MemberOrdinal")))
    throw new TypeError("intermediate-member-version-forbidden");
  if (
    nodes.fields.find(([name]) => name === "ownerEpoch")?.[1] !== "u64Hex16" ||
    nodes.fields.find(([name]) => name === "presence")?.[1] !== "physicalNodePresenceV1" ||
    byRef.fields.join("\0") !==
      "lineageKey\0presence.kind\0presence.family\0presence.codec\0presence.canonicalLength\0presence.rootHash" ||
    nodes.indexes.find(({ name }) => name === "by_logical_version")?.fields.join("\0") !==
      "lineageKey\0ownerEpoch\0logicalNodeKey\0fromCommitTs" ||
    nodes.indexes.some(({ name }) => name === "by_closed_version")
  )
    throw new TypeError(
      nodes.fields.find(([name]) => name === "ownerEpoch")?.[1] === "u64Hex16" &&
        byRef?.fields[0] !== "lineageKey"
        ? "node-ref-lineage-owner-required"
        : "node-lifetime-owner-required",
    );
  const feed = schemaTable(schema, "crdtFeedEntries");
  if (feed.fields.some(([name]) => name === "cursor"))
    throw new TypeError("durable-cursor-forbidden");
  if (
    schemaField(feed, "committedAt")[1] !== "commitTs" ||
    feed.indexes[0]?.fields.join("\0") !== "lineageKey\0epoch\0committedAt"
  )
    throw new TypeError("feed-watermark-not-commitTs");
  if (schemaTable(schema, "crdtFields").fields.some(([name]) => /head|root/i.test(name)))
    throw new TypeError("shared-mutable-head-forbidden");
  if (!schemaField(schemaTable(schema, "crdtLineageAliases"), "state")[1].includes("tombstone("))
    throw new TypeError("lineage-tombstone-required");
  if (!schemaTable(schema, "crdtGroups").fields.some(([name]) => name === "outerOwner"))
    throw new TypeError("outer-owner-required");
  if (
    schemaTable(schema, "crdtGroups").fields.some(
      ([name]) => name === "feedEntryId" || name === "outerSettlementId",
    ) ||
    schemaTable(schema, "crdtFeedEntries").fields.some(([name]) => name === "outerSettlementId") ||
    schemaTable(schema, "crdtGroups").indexes.some(({ name }) => name === "by_feedEntry")
  )
    throw new TypeError("physical-correlation-hint-forbidden");
  if (
    schemaTable(schema, "crdtContextPublications").fields.some(
      ([name]) =>
        name === "stateRoot" || name === "pageDirectoryRoot" || name === "orderDirectoryRoot",
    )
  )
    throw new TypeError("context-publication-state-pin-forbidden");
  if (
    schema.tables.some((table) =>
      table.fields.some(([name]) => /^(?:supplied|authority|metrics)/i.test(name)),
    )
  )
    throw new TypeError("caller-authority-forbidden");
  for (const [table, field] of [
    ["crdtContextPublications", "clockRoot"],
    ["crdtRootPins", "root"],
  ] as const)
    if (schemaField(schemaTable(schema, table), field)[1] !== "nodeRefV1")
      throw new TypeError("canonical-node-ref-must-be-content-addressed");
  for (const [table, field] of [
    ["crdtCheckpoints", "retentionRoot"],
    ["crdtCheckpoints", "semanticRoot"],
    ["revisionFields", "retentionRoot"],
    ["revisionFields", "semanticRoot"],
  ] as const)
    if (schemaField(schemaTable(schema, table), field)[1] !== "hex64")
      throw new TypeError("full-fold-root-must-be-digest");
};

export const parseNativeSchema = (input: unknown): NativeSchemaFixture => {
  if (!input || typeof input !== "object" || Array.isArray(input))
    throw new TypeError("native schema fixture");
  const schema = input as NativeSchemaFixture;
  if (
    Object.keys(schema).sort().join("\0") !==
    [
      "format",
      "status",
      "validators",
      "storageValidatorProjection",
      "tables",
      "restoreSurvivalCase",
      "expected",
      "mutants",
    ]
      .sort()
      .join("\0")
  )
    throw new TypeError("native schema fixture fields");
  if (
    schema.format !== "convex-crdt-native-schema/v1" ||
    schema.status !== "normative-reference-contract" ||
    !schema.validators ||
    typeof schema.validators !== "object" ||
    Array.isArray(schema.validators) ||
    !schema.storageValidatorProjection ||
    typeof schema.storageValidatorProjection !== "object" ||
    Array.isArray(schema.storageValidatorProjection) ||
    !Array.isArray(schema.tables) ||
    !Array.isArray(schema.mutants)
  )
    throw new TypeError("native schema fixture contract");
  validateNativeSchema(schema);
  return schema;
};

export const executeSchemaRestoreSurvival = (
  fixture: NativeSchemaFixture,
  mutant?: NativeRestoreMutant,
): NativeSchemaFixture["restoreSurvivalCase"]["expected"] => {
  const testCase = fixture.restoreSurvivalCase;
  if (!/^[0-9a-f]{64}$/.test(testCase.lineageKey)) throw new TypeError("restore lineage key");
  if (!/^[0-9a-f]{16}$/.test(testCase.restoredEpoch)) throw new TypeError("restore epoch");
  let checkpoints = structuredClone(testCase.checkpoints);
  if (mutant === "missingRestoredCheckpoint") checkpoints = [];
  const revisionFieldsAfterRemoval = testCase.revisionFields.filter(
    ({ revId }) => revId !== testCase.removedRevisionOwnerId,
  );
  let pinsAfterRemoval = testCase.pins.filter(
    (pin) => !(pin.kind === "revision" && pin.ownerId === testCase.removedRevisionOwnerId),
  );
  if (mutant === "semanticDigestPin") {
    const digest = checkpoints[0]?.semanticRootHash;
    pinsAfterRemoval = digest
      ? [
          {
            kind: "activeOrigin",
            ownerId: testCase.fieldId,
            ownerEpoch: "0000000000000007",
            throughCommitTs: "41",
            lifecycle: { kind: "retained" },
            rootLogicalNodeKey: "9fa4c3058dbb2946d6b849fa88e7ad4a7c6f18a64a9fa519253f9fd4f1d028c1",
            root: { family: 2, codec: 1, canonicalLength: 32, rootHash: digest },
          },
        ]
      : [];
  }
  if (mutant === "missingReusedRootPin")
    pinsAfterRemoval = pinsAfterRemoval.filter(({ root }) => root.rootHash !== "44".repeat(32));
  if (mutant === "missingSettlementRootPin")
    pinsAfterRemoval = pinsAfterRemoval.filter(
      ({ root }) => root.rootHash !== testCase.sourceRoots.settlementRoot.rootHash,
    );
  if (mutant === "duplicateRootRolePin") {
    const clock = pinsAfterRemoval.find(
      (pin) => pin.root.rootHash === testCase.sourceRoots.clockRoot.rootHash,
    )!;
    const settlement = pinsAfterRemoval.findIndex(
      (pin) => pin.root.rootHash === testCase.sourceRoots.settlementRoot.rootHash,
    );
    pinsAfterRemoval[settlement] = structuredClone(clock);
  }
  if (mutant === "missingRetentionCut") pinsAfterRemoval[0]!.throughCommitTs = null;
  if (
    pinsAfterRemoval.some(
      (pin) =>
        !/^[0-9a-f]{16}$/.test(pin.ownerEpoch) ||
        pin.throughCommitTs === null ||
        pin.lifecycle.kind !== "retained",
    )
  )
    throw new TypeError("exact-retention-cut-required");
  if (pinsAfterRemoval.length !== 5) throw new TypeError("active-origin-root-incomplete");
  const lineage = Buffer.from(testCase.lineageKey, "hex");
  const sourceOwnerEpochs = new Set(pinsAfterRemoval.map(({ ownerEpoch }) => ownerEpoch));
  if (sourceOwnerEpochs.size !== 1) throw new TypeError("active-origin-root-incomplete");
  const [sourceOwnerEpoch] = sourceOwnerEpochs;
  const sourceRoles = [
    testCase.sourceRoots.clockRoot,
    testCase.sourceRoots.stateRoot,
    testCase.sourceRoots.pageDirectoryRoot,
    testCase.sourceRoots.orderDirectoryRoot,
    testCase.sourceRoots.settlementRoot,
  ].map((root, role) => {
    const scope =
      role === 0 || role === 4
        ? Buffer.concat([lineage, u64(BigInt(`0x${sourceOwnerEpoch!}`))])
        : lineage;
    const logicalNodeKey = createHash("sha256")
      .update("convex-crdt/logical-node-root/v1\0")
      .update(Uint8Array.of(role === 0 || role === 4 ? 1 : 0))
      .update(scope)
      .update(Uint8Array.of(role))
      .digest("hex");
    return { logicalNodeKey, root };
  });
  const activePins = pinsAfterRemoval.filter(
    (pin) => pin.kind === "activeOrigin" && pin.ownerId === testCase.fieldId,
  );
  const rootPinnedAfterRevisionRemoval =
    activePins.length === sourceRoles.length &&
    sourceRoles.every(({ logicalNodeKey, root }) =>
      activePins.some(
        (pin) =>
          pin.rootLogicalNodeKey === logicalNodeKey &&
          JSON.stringify(pin.root) === JSON.stringify(root),
      ),
    );
  if (!rootPinnedAfterRevisionRemoval) throw new TypeError("active-origin-root-incomplete");
  let candidates = checkpoints.filter(
    (checkpoint) =>
      checkpoint.lineageKey === testCase.lineageKey &&
      checkpoint.epoch === testCase.restoredEpoch &&
      checkpoint.baseKind === "restored" &&
      checkpoint.throughCommitTs === null &&
      checkpoint.entryCount === "0000000000000000",
  );
  if (mutant === "revisionDependentSelection") {
    candidates = candidates.filter(() =>
      revisionFieldsAfterRemoval.some(({ revId }) => revId === testCase.removedRevisionOwnerId),
    );
    if (candidates.length === 0) throw new TypeError("source-revision-dependency-forbidden");
  }
  if (candidates.length !== 1) throw new TypeError("fresh-restored-base-not-found");
  return {
    freshReplicaBaseFound: candidates.length === 1,
    rootPinnedAfterRevisionRemoval,
    sourceRevisionRequired: revisionFieldsAfterRemoval.some(
      ({ revId }) => revId === testCase.removedRevisionOwnerId,
    ),
  };
};

export const deriveNativeSchema = (
  fixture: NativeSchemaFixture,
  mutant?: NativeSchemaMutant,
): NativeSchemaFixture["expected"] => {
  const schema = mutant ? mutateNativeSchema(fixture, mutant) : fixture;
  validateNativeSchema(schema);
  return {
    tableCount: schema.tables.length,
    indexCount: schema.tables.reduce((count, table) => count + table.indexes.length, 0),
    storageSchemaHash: storageSchemaHash(schema),
    schemaHash: schemaHash(schema),
  };
};
