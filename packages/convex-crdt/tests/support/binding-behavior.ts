import { createHash, createHmac, timingSafeEqual } from "node:crypto";
import { Buffer } from "node:buffer";

import type { CanonicalValue, Group, Operation, Scenario } from "../../src/conformance.js";

export const BINDING_MAX_PAGE_ITEMS = 64;
export const BINDING_MAX_CURSOR_BYTES = 256;
export const GROUP_REJECTION_CODES = [
  "identityConflict",
  "staleEpoch",
  "limitExceeded",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
] as const;
export const BINDING_CLAIMS = [
  "binding.bounded-reads",
  "binding.stable-position",
  "binding.identity-provenance",
  "binding.recovery",
  "binding.position-token-v1",
  "binding.group-token-v1",
  "binding.identity-token-v1",
  "binding.deterministic-list-order",
  "binding.materialized-change",
  "binding.direct-observation",
] as const;
export type GroupRejectionCode = (typeof GROUP_REJECTION_CODES)[number];

export type WriterGroup = Readonly<{ id: string; operationId: string }>;
export type WriterVisibilityGroup = WriterGroup &
  Readonly<{ targetGroupId: string; visible: boolean }>;
export type WriterCrashBoundary =
  | "writerCreate.beforeCommit"
  | "writerCreate.afterCommit"
  | "counterReserve.beforeCommit"
  | "counterReserve.afterCommit"
  | "groupPublish.afterGroupWrite"
  | "groupPublish.afterEnvelopeWrite"
  | "groupPublish.afterCommit";
export type WriterCrashState =
  | "absent"
  | "writer"
  | "counterReusable"
  | "gap"
  | "gapOnly"
  | "exactEnvelope";
export type WriterIdentityFixture = Readonly<{
  format: "convex-crdt-durable-writer/v3";
  candidateClaims: readonly string[];
  name: string;
  field: string;
  epoch: string;
  entropy: Readonly<{
    zeroActor: string;
    primaryActor: string;
    concurrentActor: string;
    restoredActor: string;
    drawLimit: 16;
  }>;
  crashOutcomes: readonly Readonly<{ boundary: WriterCrashBoundary; state: WriterCrashState }>[];
  expected: Readonly<{
    ordinary: WriterGroup;
    visibility: WriterVisibilityGroup;
    concurrent: WriterGroup;
    envelope: WriterEnvelope;
    maximumCounter: string;
    maximumGroup: WriterGroup;
    exhaustedState: "exhausted";
    restoredEpoch: string;
    restored: WriterGroup;
    writerRecord: Readonly<{
      format: "convex-crdt-writer-record/v1";
      initial: WriterRecordBytes;
      exhausted: WriterRecordBytes;
      restored: WriterRecordBytes;
    }>;
    errors: Readonly<{
      exclusiveWriter: string;
      foreignTarget: string;
      nonPriorTarget: string;
      identityConflict: string;
      entropy: string;
      counter: string;
      corrupt: string;
    }>;
    copy: Readonly<{
      identical: "duplicate";
      divergent: "identityConflict";
      locallyDetectable: false;
    }>;
    eviction: Readonly<{ state: "fresh"; counter: "0" }>;
    corruption: Readonly<{
      state: "failClosed";
      preservesBytes: true;
      unresolvedEnvelopeState: "failClosed";
      preservesEnvelopeEvidence: true;
    }>;
  }>;
}>;

export type BindingSource = Readonly<{
  id: string;
  field: string;
  epoch: string;
  path: string;
  containerId: string;
  delivery?: readonly string[];
}>;
type AnchorExpected = readonly [id: string, index: number];
export type RegisterEntry = Readonly<{ operationId: string; value: CanonicalValue }>;
export type MapEntry = Readonly<{ key: string; operationId: string; value: CanonicalValue }>;
export type SequenceEntry = Readonly<{
  id: string;
  positionId: string;
  value: CanonicalValue;
}>;
export type TextScalar = Readonly<{ id: string; value: string }>;
export type TextRun = Readonly<{ text: string; scalarIds: readonly string[] }>;
export type TextMark = Readonly<{
  key: string;
  operationId: string;
  value: CanonicalValue;
}>;
export type TreeEntry = Readonly<{
  id: string;
  parentNodeId: string | null;
  positionId: string;
  value: CanonicalValue;
}>;
export type ContainerExpected = Readonly<{
  id: string;
  kind: string;
  state?: "active" | "dormant";
}>;
export const BINDING_SURFACE = {
  register: ["assign", "get"],
  count: ["add", "get"],
  set: ["add", "retract", "has", "list"],
  map: ["assign", "retract", "get", "list"],
  sequence: ["insert", "move", "retract", "get", "list"],
  text: ["insert", "retract", "get", "list"],
  textMark: ["assign", "retract", "get", "list"],
  tree: ["insert", "move", "retract", "get", "list"],
  position: ["capture", "locate"],
  forbiddenNamespaces: ["read"],
} as const;
type BindingSurface = {
  readonly [Key in keyof typeof BINDING_SURFACE]: readonly string[];
};
export type BindingFixture = Readonly<{
  format: "convex-crdt-binding/v5";
  candidateClaims: readonly string[];
  groupRejectionCodes: readonly GroupRejectionCode[];
  surface: BindingSurface;
  name: string;
  sources: readonly BindingSource[];
  expected: Readonly<{
    register: Readonly<{ entry: RegisterEntry }>;
    count: Readonly<{ value: string }>;
    set: Readonly<{ values: readonly CanonicalValue[] }>;
    map: Readonly<{ entries: readonly MapEntry[] }>;
    sequence: Readonly<{
      entries: readonly SequenceEntry[];
      captures: readonly (string | null)[];
      locates: readonly AnchorExpected[];
    }>;
    hiddenSequence: Readonly<{
      entries: readonly SequenceEntry[];
      captures: readonly (string | null)[];
      locates: readonly AnchorExpected[];
    }>;
    text: Readonly<{
      runs: readonly TextRun[];
      gets: readonly TextScalar[];
      absent: string;
      captures: readonly (string | null)[];
      locates: readonly AnchorExpected[];
    }>;
    marks: Readonly<{ scalarId: string; entries: readonly TextMark[] }>;
    tree: Readonly<{
      roots: readonly TreeEntry[];
      parent: string;
      children: readonly TreeEntry[];
      captures: readonly (string | null)[];
      locates: readonly AnchorExpected[];
    }>;
    hiddenTree: Readonly<{
      parent: string;
      children: readonly string[];
      losingPosition: string;
      locatedIndex: number;
    }>;
    cycleTree: Readonly<{
      parent: string;
      children: readonly string[];
      suppressedPosition: string;
      locatedIndex: number;
    }>;
    container: Readonly<{
      active: ContainerExpected & { state: "active" };
      dormant: ContainerExpected & { state: "dormant" };
      unknown: ContainerExpected;
    }>;
    prefixContainer: Readonly<{
      active: ContainerExpected & { state: "active" };
      dormant: ContainerExpected & { state: "dormant" };
      unknown: ContainerExpected;
    }>;
  }>;
  recovery: Readonly<{
    field: string;
    epoch: string;
    actor: string;
    groups: readonly RecoveryGroup[];
    transientCause: RecoveryCause;
    terminalCause: RecoveryCause;
    terminalCodeSamples: readonly GroupRejectionCode[];
    localWriteCause: RecoveryCause;
    refusalOrder: readonly string[];
    materialized: readonly string[];
    incomparableOrder: Readonly<{
      groups: readonly RecoveryGroup[];
      terminalIds: readonly string[];
      expected: readonly string[];
    }>;
  }>;
  position: PositionFixture;
  groupToken: GroupTokenFixture;
  identityToken: IdentityTokenFixture;
  listOrder: ListOrderFixture;
  pageEncoding: PageEncodingFixture;
  change: ChangeFixture;
}>;

export type PageEncodingFixture = Readonly<{
  maximumBytes: 262144;
  maximumValueBytes: 196608;
  cases: readonly Readonly<{
    name: "exact" | "oneOver" | "sixtyFourLarge";
    itemCount: number;
    itemByte: number;
    itemBytes: number;
    lastItemBytes?: number;
    expectedItems: number;
    expectedBytes: number;
    continuation: boolean;
  }>[];
  textRun: Readonly<{
    text: string;
    pageScalars: number;
    expectedScalars: number;
    expectedUtf8Bytes: number;
    continuation: boolean;
  }>;
  mutants: readonly ("itemCountOnly" | "postWriteOverfull")[];
}>;

export type GroupTokenFixture = Readonly<{
  format: "CCGI/v1";
  publicProperties: readonly ["bytes", "key"];
  fieldLineageKeyHex: string;
  otherLineageKeyHex: string;
  sourceEpoch: string;
  restoredEpoch: string;
  rawGroupIdHex: string;
  unknownGroupIdHex: string;
  sourceBytesHex: string;
  restoredBytesHex: string;
  sourceKey: string;
  restoredKey: string;
  restoredIdentityKinds: readonly ("sequence" | "text" | "tree" | "container")[];
  restoredUses: readonly Readonly<{
    kind: "sequence" | "text" | "tree" | "container";
    action: "move" | "retract" | "get";
    rawIdentityHex: string;
    expected: "accepted";
  }>[];
  expected: Readonly<{
    structuredClone: "accepted";
    reopen: "accepted";
    crossScope: "scopeMismatch";
    forged: "unknownGroup";
    staleAfterRestore: "staleEpoch";
    freshReadAfterRestore: "accepted";
  }>;
}>;

export type IdentityKind = "operation" | "container" | "element" | "node" | "position";
export type IdentityTokenFixture = Readonly<{
  format: "CCII/v1";
  publicProperties: readonly ["bytes", "key"];
  fieldLineageKeyHex: string;
  otherLineageKeyHex: string;
  sourceEpoch: string;
  restoredEpoch: string;
  rawIdentityHex: string;
  unknownIdentityHex: string;
  vectors: readonly Readonly<{
    kind: IdentityKind;
    tag: number;
    bytesHex: string;
    key: string;
  }>[];
  restoredOperationBytesHex: string;
  restoredOperationKey: string;
  scalarOffset: number;
  scalarBytesHex: string;
  scalarKey: string;
  expected: Readonly<{
    structuredClone: "accepted";
    crossScope: "scopeMismatch";
    wrongKind: "wrongIdentityKind";
    forged: "unknownIdentity";
    staleAfterRestore: "staleEpoch";
    freshReadAfterRestore: "accepted";
  }>;
}>;

export type ListOrderFixture = Readonly<{
  containerIdHex: string;
  pageItems: number;
  set: Readonly<{
    entries: readonly Readonly<{ name: string; valueDigestHex: string }>[];
    expectedPages: readonly (readonly string[])[];
  }>;
  map: Readonly<{ keys: readonly string[]; expectedPages: readonly (readonly string[])[] }>;
  textMark: Readonly<{ keys: readonly string[]; expectedPages: readonly (readonly string[])[] }>;
  mutants: readonly ("javascriptUtf16" | "insertionOrder" | "cursorWithoutSelector")[];
}>;

export type PositionVector = Readonly<{
  name: string;
  container: "root" | "operationA";
  kind: "sequence" | "text" | "tree";
  parent: "operationB" | null;
  affinity: "left" | "right";
  anchor: "start" | "end" | "position" | "scalar";
  anchorId: "operationA" | "operationB" | "operationA/1" | null;
  bytesHex: string;
  key: string;
}>;

export type PositionFixture = Readonly<{
  fieldLineageKeyHex: string;
  epoch: string;
  operationA: string;
  operationB: string;
  vectors: readonly PositionVector[];
  gapLengths: readonly number[];
  historicalAnchors: readonly Readonly<{
    state: "visible" | "hidden" | "retracted" | "losing" | "moved" | "cycleSuppressed";
    visibleBefore: number;
    emits: boolean;
    left: number;
    right: number;
  }>[];
  sameTokenTwice: Readonly<{
    capturedLeft: "operationA";
    firstInserted: "operationB";
    leftPredecessors: readonly string[];
    rightPredecessors: readonly string[];
  }>;
  viewport: Readonly<{
    visibleLength: string;
    startIndex: string;
    pageItems: number;
    firstPageIndexes: readonly string[];
    continuationFirstIndex: string;
    prefixItemsRead: number;
    exactIndexAboveJsSafe: string;
    invalidCases: readonly ("staleEpoch" | "crossParent" | "cursorSelectorMismatch")[];
  }>;
  persistence: readonly ("checkpoint" | "reopen" | "futureSuffix")[];
  invalidCases: readonly string[];
}>;

export type ChangeAction = Readonly<{
  name: string;
  source: "authoring" | "import" | "recovery" | "restore";
  groupKind?: "ordinary" | "visibility";
  groupId?: string;
  targetGroupId?: string;
  visible?: boolean;
  previousEpoch?: string;
  epoch?: string;
  operation:
    | "register"
    | "count"
    | "set"
    | "map"
    | "sequenceInsert"
    | "sequenceMove"
    | "sequenceRetract"
    | "textAndMark"
    | "textRetract"
    | "markRetract"
    | "treeInsert"
    | "treeMove"
    | "treeRetract"
    | "containerActivate"
    | "containerDeactivate"
    | "reset";
  wins: boolean;
}>;

export type ChangeFixture = Readonly<{
  fieldLineage: string;
  replicaId: string;
  cursorKey: string;
  lineageHash: string;
  cursorVectors: readonly Readonly<{
    name: string;
    phase: "baseline" | "steady";
    version: string;
    ordinal: number;
    materializedKey: string;
    cursor: string;
  }>[];
  limits: Readonly<{
    pageItems: number;
    versionItems: number;
    versionBytes: number;
    retainedVersions: number;
    retainedBytes: number;
    ownerDepth: number;
    cursorBytes: number;
  }>;
  actions: readonly ChangeAction[];
  ownerDepthCases: readonly Readonly<{ depth: number; outcome: "accepted" | "limitExceeded" }>[];
  itemEncoding: Readonly<{
    actors: Readonly<Record<string, string>>;
    vectors: readonly Readonly<{
      name: string;
      item: EncodableChangeItem;
      bytesHex: string;
      byteLength: number;
    }>[];
  }>;
  overflowCases: readonly Readonly<{
    mode: "itemLimit" | "overItemLimit" | "byteLimit" | "overByteLimit";
    count?: number;
    totalBytes?: number;
    outcome: "items" | "reset";
  }>[];
  retentionCases: readonly Readonly<{
    mode: "atBothLimits" | "overVersionLimit" | "overByteLimit" | "singleOversizedVersion";
    versions: number;
    totalBytes?: number;
    floor: string;
  }>[];
  lifecycle: readonly ("coalesced" | "unsubscribed" | "suspended" | "reopen" | "restore")[];
  baseline: Readonly<{
    highWater: string;
    stableKeys: number;
    writesDuringScan: number;
    pageItems: number;
  }>;
  authorResultBeforeCallback: boolean;
}>;

function object(input: unknown, path: string): Record<string, unknown> {
  if (input === null || typeof input !== "object" || Array.isArray(input)) {
    throw new TypeError(`${path} must be an object`);
  }
  return input as Record<string, unknown>;
}

function exact(
  value: Record<string, unknown>,
  required: readonly string[],
  path: string,
  optional: readonly string[] = [],
): void {
  const allowed = new Set([...required, ...optional]);
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
  for (const key of required) {
    if (!(key in value)) throw new TypeError(`${path}.${key} is required but absent`);
  }
}

function text(input: unknown, path: string): string {
  if (typeof input !== "string" || input.length === 0)
    throw new TypeError(`${path} must be nonempty`);
  return input;
}

function stringValue(input: unknown, path: string): string {
  if (typeof input !== "string") throw new TypeError(`${path} must be a string`);
  return input;
}

function array<T>(input: unknown, path: string, parse: (value: unknown, path: string) => T): T[] {
  if (!Array.isArray(input)) throw new TypeError(`${path} must be an array`);
  return input.map((value, index) => parse(value, `${path}[${index}]`));
}

function nullableText(input: unknown, path: string): string | null {
  return input === null ? null : text(input, path);
}

function index(input: unknown, path: string): number {
  if (!Number.isSafeInteger(input) || (input as number) < 0)
    throw new TypeError(`${path} must be an index`);
  return input as number;
}

function booleanValue(input: unknown, path: string): boolean {
  if (typeof input !== "boolean") throw new TypeError(`${path} must be a boolean`);
  return input;
}

function member<const Values extends readonly string[]>(
  input: unknown,
  path: string,
  values: Values,
): Values[number] {
  if (typeof input !== "string" || !values.includes(input)) {
    throw new TypeError(`${path} is not a registered member`);
  }
  return input as Values[number];
}

function lowercaseHex(input: unknown, path: string, bytes?: number): string {
  const value = stringValue(input, path);
  if (
    value.length % 2 !== 0 ||
    (bytes !== undefined && value.length !== bytes * 2) ||
    !/^[0-9a-f]*$/.test(value)
  ) {
    throw new TypeError(`${path} must be canonical lowercase hex`);
  }
  return value;
}

function anchorExpected(input: unknown, path: string): AnchorExpected {
  const value = array(input, path, (item) => item);
  if (value.length !== 2) throw new TypeError(`${path} must contain identity and index`);
  return [text(value[0], `${path}[0]`), index(value[1], `${path}[1]`)];
}

function cause(input: unknown, path: string): RecoveryCause {
  const value = object(input, path);
  exact(value, ["message"], path, ["code"]);
  return {
    ...(value.code === undefined ? {} : { code: text(value.code, `${path}.code`) }),
    message: text(value.message, `${path}.message`),
  };
}

function groupRejectionCode(input: unknown, path: string): GroupRejectionCode {
  if (!GROUP_REJECTION_CODES.includes(input as GroupRejectionCode)) {
    throw new TypeError(`${path} must be a registered group rejection code`);
  }
  return input as GroupRejectionCode;
}

function writerGroup(input: unknown, path: string): WriterGroup {
  const value = object(input, path);
  exact(value, ["id", "operationId"], path);
  const result = {
    id: text(value.id, `${path}.id`),
    operationId: text(value.operationId, `${path}.operationId`),
  };
  if (result.operationId !== `${result.id}:0`) {
    throw new TypeError(`${path}.operationId must belong to its group`);
  }
  return result;
}

export function parseWriterIdentityFixture(input: unknown): WriterIdentityFixture {
  const value = object(input, "writerIdentity");
  exact(
    value,
    ["format", "candidateClaims", "name", "field", "epoch", "entropy", "crashOutcomes", "expected"],
    "writerIdentity",
  );
  if (value.format !== "convex-crdt-durable-writer/v3") {
    throw new TypeError("writerIdentity.format is unsupported");
  }
  const entropyValue = object(value.entropy, "writerIdentity.entropy");
  exact(
    entropyValue,
    ["zeroActor", "primaryActor", "concurrentActor", "restoredActor", "drawLimit"],
    "writerIdentity.entropy",
  );
  const actor = (input: unknown, path: string): string => {
    const result = text(input, path);
    if (!/^[0-9a-f]{32}$/.test(result)) throw new TypeError(`${path} must be 16 lowercase bytes`);
    return result;
  };
  const entropyValueParsed = {
    zeroActor: actor(entropyValue.zeroActor, "writerIdentity.entropy.zeroActor"),
    primaryActor: actor(entropyValue.primaryActor, "writerIdentity.entropy.primaryActor"),
    concurrentActor: actor(entropyValue.concurrentActor, "writerIdentity.entropy.concurrentActor"),
    restoredActor: actor(entropyValue.restoredActor, "writerIdentity.entropy.restoredActor"),
    drawLimit: index(entropyValue.drawLimit, "writerIdentity.entropy.drawLimit"),
  };
  if (entropyValueParsed.zeroActor !== "0".repeat(32) || entropyValueParsed.drawLimit !== 16) {
    throw new TypeError("writerIdentity entropy retry contract is invalid");
  }
  const entropy = { ...entropyValueParsed, drawLimit: 16 as const };
  const crashBoundaries = new Set<WriterCrashBoundary>([
    "writerCreate.beforeCommit",
    "writerCreate.afterCommit",
    "counterReserve.beforeCommit",
    "counterReserve.afterCommit",
    "groupPublish.afterGroupWrite",
    "groupPublish.afterEnvelopeWrite",
    "groupPublish.afterCommit",
  ]);
  const crashStates = new Set<WriterCrashState>([
    "absent",
    "writer",
    "counterReusable",
    "gap",
    "gapOnly",
    "exactEnvelope",
  ]);
  const crashOutcomes = array(
    value.crashOutcomes,
    "writerIdentity.crashOutcomes",
    (input, path) => {
      const crash = object(input, path);
      exact(crash, ["boundary", "state"], path);
      const boundary = text(crash.boundary, `${path}.boundary`) as WriterCrashBoundary;
      const state = text(crash.state, `${path}.state`) as WriterCrashState;
      if (!crashBoundaries.has(boundary)) throw new TypeError(`${path}.boundary is unknown`);
      if (!crashStates.has(state)) throw new TypeError(`${path}.state is unknown`);
      return { boundary, state };
    },
  );
  if (
    crashOutcomes.length !== crashBoundaries.size ||
    new Set(crashOutcomes.map(({ boundary }) => boundary)).size !== crashBoundaries.size
  ) {
    throw new TypeError("writerIdentity.crashOutcomes must cover every boundary exactly once");
  }
  const exactCrashStates = new Map<WriterCrashBoundary, WriterCrashState>([
    ["writerCreate.beforeCommit", "absent"],
    ["writerCreate.afterCommit", "writer"],
    ["counterReserve.beforeCommit", "counterReusable"],
    ["counterReserve.afterCommit", "gap"],
    ["groupPublish.afterGroupWrite", "gapOnly"],
    ["groupPublish.afterEnvelopeWrite", "gapOnly"],
    ["groupPublish.afterCommit", "exactEnvelope"],
  ]);
  if (crashOutcomes.some(({ boundary, state }) => exactCrashStates.get(boundary) !== state)) {
    throw new TypeError("writerIdentity.crashOutcomes state mapping is invalid");
  }
  const expected = object(value.expected, "writerIdentity.expected");
  exact(
    expected,
    [
      "ordinary",
      "visibility",
      "concurrent",
      "envelope",
      "maximumCounter",
      "maximumGroup",
      "exhaustedState",
      "restoredEpoch",
      "restored",
      "writerRecord",
      "errors",
      "copy",
      "eviction",
      "corruption",
    ],
    "writerIdentity.expected",
  );
  const ordinary = writerGroup(expected.ordinary, "writerIdentity.expected.ordinary");
  const visibilityValue = object(expected.visibility, "writerIdentity.expected.visibility");
  exact(
    visibilityValue,
    ["id", "operationId", "targetGroupId", "visible"],
    "writerIdentity.expected.visibility",
  );
  const visibilityGroup = writerGroup(
    { id: visibilityValue.id, operationId: visibilityValue.operationId },
    "writerIdentity.expected.visibility",
  );
  if (typeof visibilityValue.visible !== "boolean") {
    throw new TypeError("writerIdentity.expected.visibility.visible must be boolean");
  }
  const visibility = {
    ...visibilityGroup,
    targetGroupId: text(
      visibilityValue.targetGroupId,
      "writerIdentity.expected.visibility.targetGroupId",
    ),
    visible: visibilityValue.visible,
  };
  if (visibility.targetGroupId !== ordinary.id) {
    throw new TypeError("writerIdentity visibility must target the ordinary group");
  }
  const envelopeValue = object(expected.envelope, "writerIdentity.expected.envelope");
  exact(
    envelopeValue,
    ["id", "groupId", "bodyHex", "byteLength", "sha256"],
    "writerIdentity.expected.envelope",
  );
  const envelope = {
    id: text(envelopeValue.id, "writerIdentity.expected.envelope.id"),
    groupId: text(envelopeValue.groupId, "writerIdentity.expected.envelope.groupId"),
    bodyHex: text(envelopeValue.bodyHex, "writerIdentity.expected.envelope.bodyHex"),
    byteLength: index(envelopeValue.byteLength, "writerIdentity.expected.envelope.byteLength"),
    sha256: text(envelopeValue.sha256, "writerIdentity.expected.envelope.sha256"),
  };
  if (
    !/^(?:[0-9a-f]{2})+$/.test(envelope.bodyHex) ||
    envelope.byteLength !== envelope.bodyHex.length / 2 ||
    !/^[0-9a-f]{64}$/.test(envelope.sha256) ||
    writerSha256Hex(writerHexBytes(envelope.bodyHex)) !== envelope.sha256 ||
    envelope.groupId !== ordinary.id
  ) {
    throw new TypeError("writerIdentity expected envelope is invalid");
  }
  const errorsValue = object(expected.errors, "writerIdentity.expected.errors");
  exact(
    errorsValue,
    [
      "exclusiveWriter",
      "foreignTarget",
      "nonPriorTarget",
      "identityConflict",
      "entropy",
      "counter",
      "corrupt",
    ],
    "writerIdentity.expected.errors",
  );
  const copyValue = object(expected.copy, "writerIdentity.expected.copy");
  exact(copyValue, ["identical", "divergent", "locallyDetectable"], "writerIdentity.expected.copy");
  if (
    copyValue.identical !== "duplicate" ||
    copyValue.divergent !== "identityConflict" ||
    copyValue.locallyDetectable !== false
  ) {
    throw new TypeError("writerIdentity.expected.copy is invalid");
  }
  const evictionValue = object(expected.eviction, "writerIdentity.expected.eviction");
  exact(evictionValue, ["state", "counter"], "writerIdentity.expected.eviction");
  if (evictionValue.state !== "fresh" || evictionValue.counter !== "0") {
    throw new TypeError("writerIdentity.expected.eviction is invalid");
  }
  const corruptionValue = object(expected.corruption, "writerIdentity.expected.corruption");
  exact(
    corruptionValue,
    ["state", "preservesBytes", "unresolvedEnvelopeState", "preservesEnvelopeEvidence"],
    "writerIdentity.expected.corruption",
  );
  if (
    corruptionValue.state !== "failClosed" ||
    corruptionValue.preservesBytes !== true ||
    corruptionValue.unresolvedEnvelopeState !== "failClosed" ||
    corruptionValue.preservesEnvelopeEvidence !== true
  ) {
    throw new TypeError("writerIdentity.expected.corruption is invalid");
  }
  const maximumCounter = text(expected.maximumCounter, "writerIdentity.expected.maximumCounter");
  if (maximumCounter !== ((1n << 64n) - 1n).toString()) {
    throw new TypeError("writerIdentity.expected.maximumCounter must be u64::MAX");
  }
  if (expected.exhaustedState !== "exhausted") {
    throw new TypeError("writerIdentity.expected.exhaustedState is invalid");
  }
  const candidateClaims = array(value.candidateClaims, "writerIdentity.candidateClaims", text);
  const exactCandidateClaims = [
    "group.actor-counter",
    "group.actor-scoped-visibility",
    "binding.durable-writer",
  ];
  if (JSON.stringify(candidateClaims) !== JSON.stringify(exactCandidateClaims)) {
    throw new TypeError("writerIdentity.candidateClaims are invalid");
  }
  const epoch = text(value.epoch, "writerIdentity.epoch");
  const restoredEpoch = text(expected.restoredEpoch, "writerIdentity.expected.restoredEpoch");
  if (writerEpoch(restoredEpoch) <= writerEpoch(epoch)) {
    throw new TypeError("writerIdentity restored epoch must advance as canonical u64");
  }
  const writerRecordValue = object(expected.writerRecord, "writerIdentity.expected.writerRecord");
  exact(
    writerRecordValue,
    ["format", "initial", "exhausted", "restored"],
    "writerIdentity.expected.writerRecord",
  );
  if (writerRecordValue.format !== "convex-crdt-writer-record/v1") {
    throw new TypeError("writerIdentity.expected.writerRecord.format is unsupported");
  }
  const recordBytes = (input: unknown, path: string): WriterRecordBytes => {
    const record = object(input, path);
    exact(record, ["bytesHex", "byteLength", "checksum"], path);
    const result = {
      bytesHex: text(record.bytesHex, `${path}.bytesHex`),
      byteLength: index(record.byteLength, `${path}.byteLength`),
      checksum: text(record.checksum, `${path}.checksum`),
    };
    if (
      !/^(?:[0-9a-f]{2})+$/.test(result.bytesHex) ||
      result.byteLength !== result.bytesHex.length / 2 ||
      !/^[0-9a-f]{8}$/.test(result.checksum) ||
      writerChecksum(writerHexBytes(result.bytesHex)) !== result.checksum
    ) {
      throw new TypeError(`${path} is not canonical writer record bytes`);
    }
    return result;
  };
  return {
    format: "convex-crdt-durable-writer/v3",
    candidateClaims,
    name: text(value.name, "writerIdentity.name"),
    field: text(value.field, "writerIdentity.field"),
    epoch,
    entropy,
    crashOutcomes,
    expected: {
      ordinary,
      visibility,
      concurrent: writerGroup(expected.concurrent, "writerIdentity.expected.concurrent"),
      envelope,
      maximumCounter,
      maximumGroup: writerGroup(expected.maximumGroup, "writerIdentity.expected.maximumGroup"),
      exhaustedState: "exhausted",
      restoredEpoch,
      restored: writerGroup(expected.restored, "writerIdentity.expected.restored"),
      writerRecord: {
        format: "convex-crdt-writer-record/v1",
        initial: recordBytes(
          writerRecordValue.initial,
          "writerIdentity.expected.writerRecord.initial",
        ),
        exhausted: recordBytes(
          writerRecordValue.exhausted,
          "writerIdentity.expected.writerRecord.exhausted",
        ),
        restored: recordBytes(
          writerRecordValue.restored,
          "writerIdentity.expected.writerRecord.restored",
        ),
      },
      errors: {
        exclusiveWriter: text(
          errorsValue.exclusiveWriter,
          "writerIdentity.expected.errors.exclusiveWriter",
        ),
        foreignTarget: text(
          errorsValue.foreignTarget,
          "writerIdentity.expected.errors.foreignTarget",
        ),
        nonPriorTarget: text(
          errorsValue.nonPriorTarget,
          "writerIdentity.expected.errors.nonPriorTarget",
        ),
        identityConflict: text(
          errorsValue.identityConflict,
          "writerIdentity.expected.errors.identityConflict",
        ),
        entropy: text(errorsValue.entropy, "writerIdentity.expected.errors.entropy"),
        counter: text(errorsValue.counter, "writerIdentity.expected.errors.counter"),
        corrupt: text(errorsValue.corrupt, "writerIdentity.expected.errors.corrupt"),
      },
      copy: { identical: "duplicate", divergent: "identityConflict", locallyDetectable: false },
      eviction: { state: "fresh", counter: "0" },
      corruption: {
        state: "failClosed",
        preservesBytes: true,
        unresolvedEnvelopeState: "failClosed",
        preservesEnvelopeEvidence: true,
      },
    },
  };
}

const KINDS = new Set(["register", "count", "set", "map", "sequence", "text", "tree"]);

function canonical(input: unknown, path: string): CanonicalValue {
  const value = object(input, path);
  const type = text(value.type, `${path}.type`);
  if (type === "null") {
    exact(value, ["type"], path);
    return { type };
  }
  if (type === "boolean") {
    exact(value, ["type", "value"], path);
    if (typeof value.value !== "boolean") throw new TypeError(`${path}.value must be boolean`);
    return { type, value: value.value };
  }
  if (type === "string") {
    exact(value, ["type", "value"], path);
    return { type, value: stringValue(value.value, `${path}.value`) };
  }
  if (type === "integer") {
    exact(value, ["type", "value"], path);
    return { type, value: text(value.value, `${path}.value`) };
  }
  if (type === "float") {
    exact(value, ["type", "bits"], path);
    return { type, bits: text(value.bits, `${path}.bits`) };
  }
  if (type === "bytes") {
    exact(value, ["type", "base64"], path);
    return { type, base64: text(value.base64, `${path}.base64`) };
  }
  if (type === "container") {
    exact(value, ["type", "containerId", "kind"], path);
    const kind = text(value.kind, `${path}.kind`);
    if (!KINDS.has(kind)) throw new TypeError(`${path}.kind is unknown`);
    return {
      type,
      containerId: text(value.containerId, `${path}.containerId`),
      kind: kind as Extract<CanonicalValue, { type: "container" }>["kind"],
    };
  }
  if (type === "array") {
    exact(value, ["type", "items"], path);
    return { type, items: array(value.items, `${path}.items`, canonical) };
  }
  if (type === "object") {
    exact(value, ["type", "entries"], path);
    return {
      type,
      entries: array(value.entries, `${path}.entries`, (input, entryPath) => {
        const entry = object(input, entryPath);
        exact(entry, ["key", "value"], entryPath);
        return {
          key: stringValue(entry.key, `${entryPath}.key`),
          value: canonical(entry.value, `${entryPath}.value`),
        };
      }),
    };
  }
  throw new TypeError(`${path}.type is unknown`);
}

function registerEntry(input: unknown, path: string): RegisterEntry {
  const value = object(input, path);
  exact(value, ["operationId", "value"], path);
  return {
    operationId: text(value.operationId, `${path}.operationId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function mapEntry(input: unknown, path: string): MapEntry {
  const value = object(input, path);
  exact(value, ["key", "operationId", "value"], path);
  return {
    key: text(value.key, `${path}.key`),
    operationId: text(value.operationId, `${path}.operationId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function sequenceEntry(input: unknown, path: string): SequenceEntry {
  const value = object(input, path);
  exact(value, ["id", "positionId", "value"], path);
  return {
    id: text(value.id, `${path}.id`),
    positionId: text(value.positionId, `${path}.positionId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function textRun(input: unknown, path: string): TextRun {
  const value = object(input, path);
  exact(value, ["text", "scalarIds"], path);
  return {
    text: text(value.text, `${path}.text`),
    scalarIds: array(value.scalarIds, `${path}.scalarIds`, text),
  };
}

function textScalar(input: unknown, path: string): TextScalar {
  const value = object(input, path);
  exact(value, ["id", "value"], path);
  return { id: text(value.id, `${path}.id`), value: text(value.value, `${path}.value`) };
}

function textMark(input: unknown, path: string): TextMark {
  const value = object(input, path);
  exact(value, ["key", "operationId", "value"], path);
  return {
    key: text(value.key, `${path}.key`),
    operationId: text(value.operationId, `${path}.operationId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function treeEntry(input: unknown, path: string): TreeEntry {
  const value = object(input, path);
  exact(value, ["id", "parentNodeId", "positionId", "value"], path);
  return {
    id: text(value.id, `${path}.id`),
    parentNodeId: nullableText(value.parentNodeId, `${path}.parentNodeId`),
    positionId: text(value.positionId, `${path}.positionId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function containerExpected(input: unknown, path: string, state: boolean): ContainerExpected {
  const value = object(input, path);
  exact(value, ["id", "kind", ...(state ? ["state"] : [])], path);
  const result: ContainerExpected = {
    id: text(value.id, `${path}.id`),
    kind: text(value.kind, `${path}.kind`),
    ...(state ? { state: text(value.state, `${path}.state`) as "active" | "dormant" } : {}),
  };
  if (!KINDS.has(result.kind)) throw new TypeError(`${path}.kind is unknown`);
  if (state && result.state !== "active" && result.state !== "dormant")
    throw new TypeError(`${path}.state is unknown`);
  return result;
}

function parsePositionFixture(input: unknown): PositionFixture {
  const path = "binding.position";
  const value = object(input, path);
  exact(
    value,
    [
      "fieldLineageKeyHex",
      "epoch",
      "operationA",
      "operationB",
      "vectors",
      "gapLengths",
      "historicalAnchors",
      "sameTokenTwice",
      "viewport",
      "persistence",
      "invalidCases",
    ],
    path,
  );
  const operationA = lowercaseHex(value.operationA, `${path}.operationA`, 25);
  const operationB = lowercaseHex(value.operationB, `${path}.operationB`, 25);
  const vectors = array(value.vectors, `${path}.vectors`, (input, vectorPath) => {
    const vector = object(input, vectorPath);
    exact(
      vector,
      ["name", "container", "kind", "parent", "affinity", "anchor", "anchorId", "bytesHex", "key"],
      vectorPath,
    );
    return {
      name: text(vector.name, `${vectorPath}.name`),
      container: member(vector.container, `${vectorPath}.container`, [
        "root",
        "operationA",
      ] as const),
      kind: member(vector.kind, `${vectorPath}.kind`, ["sequence", "text", "tree"] as const),
      parent:
        vector.parent === null
          ? null
          : member(vector.parent, `${vectorPath}.parent`, ["operationB"] as const),
      affinity: member(vector.affinity, `${vectorPath}.affinity`, ["left", "right"] as const),
      anchor: member(vector.anchor, `${vectorPath}.anchor`, [
        "start",
        "end",
        "position",
        "scalar",
      ] as const),
      anchorId:
        vector.anchorId === null
          ? null
          : member(vector.anchorId, `${vectorPath}.anchorId`, [
              "operationA",
              "operationB",
              "operationA/1",
            ] as const),
      bytesHex: lowercaseHex(vector.bytesHex, `${vectorPath}.bytesHex`),
      key: text(vector.key, `${vectorPath}.key`),
    };
  });
  const historicalAnchors = array(
    value.historicalAnchors,
    `${path}.historicalAnchors`,
    (input, anchorPath) => {
      const anchor = object(input, anchorPath);
      exact(anchor, ["state", "visibleBefore", "emits", "left", "right"], anchorPath);
      return {
        state: member(anchor.state, `${anchorPath}.state`, [
          "visible",
          "hidden",
          "retracted",
          "losing",
          "moved",
          "cycleSuppressed",
        ] as const),
        visibleBefore: index(anchor.visibleBefore, `${anchorPath}.visibleBefore`),
        emits: booleanValue(anchor.emits, `${anchorPath}.emits`),
        left: index(anchor.left, `${anchorPath}.left`),
        right: index(anchor.right, `${anchorPath}.right`),
      };
    },
  );
  const same = object(value.sameTokenTwice, `${path}.sameTokenTwice`);
  exact(
    same,
    ["capturedLeft", "firstInserted", "leftPredecessors", "rightPredecessors"],
    `${path}.sameTokenTwice`,
  );
  const viewport = object(value.viewport, `${path}.viewport`);
  exact(
    viewport,
    [
      "visibleLength",
      "startIndex",
      "pageItems",
      "firstPageIndexes",
      "continuationFirstIndex",
      "prefixItemsRead",
      "exactIndexAboveJsSafe",
      "invalidCases",
    ],
    `${path}.viewport`,
  );
  const result: PositionFixture = {
    fieldLineageKeyHex: lowercaseHex(value.fieldLineageKeyHex, `${path}.fieldLineageKeyHex`, 32),
    epoch: text(value.epoch, `${path}.epoch`),
    operationA,
    operationB,
    vectors,
    gapLengths: array(value.gapLengths, `${path}.gapLengths`, index),
    historicalAnchors,
    sameTokenTwice: {
      capturedLeft: member(same.capturedLeft, `${path}.sameTokenTwice.capturedLeft`, [
        "operationA",
      ] as const),
      firstInserted: member(same.firstInserted, `${path}.sameTokenTwice.firstInserted`, [
        "operationB",
      ] as const),
      leftPredecessors: array(
        same.leftPredecessors,
        `${path}.sameTokenTwice.leftPredecessors`,
        text,
      ),
      rightPredecessors: array(
        same.rightPredecessors,
        `${path}.sameTokenTwice.rightPredecessors`,
        text,
      ),
    },
    viewport: {
      visibleLength: text(viewport.visibleLength, `${path}.viewport.visibleLength`),
      startIndex: text(viewport.startIndex, `${path}.viewport.startIndex`),
      pageItems: index(viewport.pageItems, `${path}.viewport.pageItems`),
      firstPageIndexes: array(viewport.firstPageIndexes, `${path}.viewport.firstPageIndexes`, text),
      continuationFirstIndex: text(
        viewport.continuationFirstIndex,
        `${path}.viewport.continuationFirstIndex`,
      ),
      prefixItemsRead: index(viewport.prefixItemsRead, `${path}.viewport.prefixItemsRead`),
      exactIndexAboveJsSafe: text(
        viewport.exactIndexAboveJsSafe,
        `${path}.viewport.exactIndexAboveJsSafe`,
      ),
      invalidCases: array(
        value.viewport && viewport.invalidCases,
        `${path}.viewport.invalidCases`,
        (v, p) => member(v, p, ["staleEpoch", "crossParent", "cursorSelectorMismatch"] as const),
      ),
    },
    persistence: array(value.persistence, `${path}.persistence`, (item, itemPath) =>
      member(item, itemPath, ["checkpoint", "reopen", "futureSuffix"] as const),
    ),
    invalidCases: array(value.invalidCases, `${path}.invalidCases`, text),
  };
  if (BigInt(result.epoch).toString() !== result.epoch)
    throw new TypeError(`${path}.epoch must be canonical u64`);
  if (new Set(result.vectors.map(({ name }) => name)).size !== result.vectors.length)
    throw new TypeError(`${path}.vectors contains duplicate names`);
  return result;
}

function parseGroupTokenFixture(input: unknown): GroupTokenFixture {
  const path = "binding.groupToken";
  const value = object(input, path);
  exact(
    value,
    [
      "format",
      "publicProperties",
      "fieldLineageKeyHex",
      "otherLineageKeyHex",
      "sourceEpoch",
      "restoredEpoch",
      "rawGroupIdHex",
      "unknownGroupIdHex",
      "sourceBytesHex",
      "restoredBytesHex",
      "sourceKey",
      "restoredKey",
      "restoredIdentityKinds",
      "restoredUses",
      "expected",
    ],
    path,
  );
  if (value.format !== "CCGI/v1") throw new TypeError(`${path}.format is unsupported`);
  const publicProperties = array(value.publicProperties, `${path}.publicProperties`, text);
  if (publicProperties.join("\0") !== "bytes\0key")
    throw new TypeError(`${path}.publicProperties must be bytes,key`);
  const expected = object(value.expected, `${path}.expected`);
  exact(
    expected,
    [
      "structuredClone",
      "reopen",
      "crossScope",
      "forged",
      "staleAfterRestore",
      "freshReadAfterRestore",
    ],
    `${path}.expected`,
  );
  return {
    format: "CCGI/v1",
    publicProperties: ["bytes", "key"],
    fieldLineageKeyHex: lowercaseHex(value.fieldLineageKeyHex, `${path}.fieldLineageKeyHex`, 32),
    otherLineageKeyHex: lowercaseHex(value.otherLineageKeyHex, `${path}.otherLineageKeyHex`, 32),
    sourceEpoch: text(value.sourceEpoch, `${path}.sourceEpoch`),
    restoredEpoch: text(value.restoredEpoch, `${path}.restoredEpoch`),
    rawGroupIdHex: lowercaseHex(value.rawGroupIdHex, `${path}.rawGroupIdHex`, 24),
    unknownGroupIdHex: lowercaseHex(value.unknownGroupIdHex, `${path}.unknownGroupIdHex`, 24),
    sourceBytesHex: lowercaseHex(value.sourceBytesHex, `${path}.sourceBytesHex`, 69),
    restoredBytesHex: lowercaseHex(value.restoredBytesHex, `${path}.restoredBytesHex`, 69),
    sourceKey: text(value.sourceKey, `${path}.sourceKey`),
    restoredKey: text(value.restoredKey, `${path}.restoredKey`),
    restoredIdentityKinds: array(
      value.restoredIdentityKinds,
      `${path}.restoredIdentityKinds`,
      (v, p) => member(v, p, ["sequence", "text", "tree", "container"] as const),
    ),
    restoredUses: array(value.restoredUses, `${path}.restoredUses`, (input, usePath) => {
      const restoredUse = object(input, usePath);
      exact(restoredUse, ["kind", "action", "rawIdentityHex", "expected"], usePath);
      return {
        kind: member(restoredUse.kind, `${usePath}.kind`, [
          "sequence",
          "text",
          "tree",
          "container",
        ] as const),
        action: member(restoredUse.action, `${usePath}.action`, [
          "move",
          "retract",
          "get",
        ] as const),
        rawIdentityHex: lowercaseHex(restoredUse.rawIdentityHex, `${usePath}.rawIdentityHex`),
        expected: member(restoredUse.expected, `${usePath}.expected`, ["accepted"] as const),
      };
    }),
    expected: {
      structuredClone: member(expected.structuredClone, `${path}.expected.structuredClone`, [
        "accepted",
      ] as const),
      reopen: member(expected.reopen, `${path}.expected.reopen`, ["accepted"] as const),
      crossScope: member(expected.crossScope, `${path}.expected.crossScope`, [
        "scopeMismatch",
      ] as const),
      forged: member(expected.forged, `${path}.expected.forged`, ["unknownGroup"] as const),
      staleAfterRestore: member(expected.staleAfterRestore, `${path}.expected.staleAfterRestore`, [
        "staleEpoch",
      ] as const),
      freshReadAfterRestore: member(
        expected.freshReadAfterRestore,
        `${path}.expected.freshReadAfterRestore`,
        ["accepted"] as const,
      ),
    },
  };
}

function parseIdentityTokenFixture(input: unknown): IdentityTokenFixture {
  const path = "binding.identityToken";
  const value = object(input, path);
  exact(
    value,
    [
      "format",
      "publicProperties",
      "fieldLineageKeyHex",
      "otherLineageKeyHex",
      "sourceEpoch",
      "restoredEpoch",
      "rawIdentityHex",
      "unknownIdentityHex",
      "vectors",
      "restoredOperationBytesHex",
      "restoredOperationKey",
      "scalarOffset",
      "scalarBytesHex",
      "scalarKey",
      "expected",
    ],
    path,
  );
  if (value.format !== "CCII/v1") throw new TypeError(`${path}.format is unsupported`);
  const publicProperties = array(value.publicProperties, `${path}.publicProperties`, text);
  if (publicProperties.join("\0") !== "bytes\0key")
    throw new TypeError(`${path}.publicProperties must be bytes,key`);
  const kinds = ["operation", "container", "element", "node", "position"] as const;
  const vectors = array(value.vectors, `${path}.vectors`, (input, vectorPath) => {
    const vector = object(input, vectorPath);
    exact(vector, ["kind", "tag", "bytesHex", "key"], vectorPath);
    const kind = member(vector.kind, `${vectorPath}.kind`, kinds);
    const tag = index(vector.tag, `${vectorPath}.tag`);
    if (tag !== kinds.indexOf(kind) + 1) throw new TypeError(`${vectorPath}.tag differs from kind`);
    return {
      kind,
      tag,
      bytesHex: lowercaseHex(vector.bytesHex, `${vectorPath}.bytesHex`, 71),
      key: text(vector.key, `${vectorPath}.key`),
    };
  });
  if (vectors.length !== kinds.length || vectors.some(({ kind }, at) => kind !== kinds[at]))
    throw new TypeError(`${path}.vectors must contain the exact identity-kind order`);
  const expected = object(value.expected, `${path}.expected`);
  exact(
    expected,
    [
      "structuredClone",
      "crossScope",
      "wrongKind",
      "forged",
      "staleAfterRestore",
      "freshReadAfterRestore",
    ],
    `${path}.expected`,
  );
  return {
    format: "CCII/v1",
    publicProperties: ["bytes", "key"],
    fieldLineageKeyHex: lowercaseHex(value.fieldLineageKeyHex, `${path}.fieldLineageKeyHex`, 32),
    otherLineageKeyHex: lowercaseHex(value.otherLineageKeyHex, `${path}.otherLineageKeyHex`, 32),
    sourceEpoch: text(value.sourceEpoch, `${path}.sourceEpoch`),
    restoredEpoch: text(value.restoredEpoch, `${path}.restoredEpoch`),
    rawIdentityHex: lowercaseHex(value.rawIdentityHex, `${path}.rawIdentityHex`, 25),
    unknownIdentityHex: lowercaseHex(value.unknownIdentityHex, `${path}.unknownIdentityHex`, 25),
    vectors,
    restoredOperationBytesHex: lowercaseHex(
      value.restoredOperationBytesHex,
      `${path}.restoredOperationBytesHex`,
      71,
    ),
    restoredOperationKey: text(value.restoredOperationKey, `${path}.restoredOperationKey`),
    scalarOffset: index(value.scalarOffset, `${path}.scalarOffset`),
    scalarBytesHex: lowercaseHex(value.scalarBytesHex, `${path}.scalarBytesHex`, 73),
    scalarKey: text(value.scalarKey, `${path}.scalarKey`),
    expected: {
      structuredClone: member(expected.structuredClone, `${path}.expected.structuredClone`, [
        "accepted",
      ] as const),
      crossScope: member(expected.crossScope, `${path}.expected.crossScope`, [
        "scopeMismatch",
      ] as const),
      wrongKind: member(expected.wrongKind, `${path}.expected.wrongKind`, [
        "wrongIdentityKind",
      ] as const),
      forged: member(expected.forged, `${path}.expected.forged`, ["unknownIdentity"] as const),
      staleAfterRestore: member(expected.staleAfterRestore, `${path}.expected.staleAfterRestore`, [
        "staleEpoch",
      ] as const),
      freshReadAfterRestore: member(
        expected.freshReadAfterRestore,
        `${path}.expected.freshReadAfterRestore`,
        ["accepted"] as const,
      ),
    },
  };
}

function parseListOrderFixture(input: unknown): ListOrderFixture {
  const path = "binding.listOrder";
  const value = object(input, path);
  exact(value, ["containerIdHex", "pageItems", "set", "map", "textMark", "mutants"], path);
  const set = object(value.set, `${path}.set`);
  exact(set, ["entries", "expectedPages"], `${path}.set`);
  const map = object(value.map, `${path}.map`);
  exact(map, ["keys", "expectedPages"], `${path}.map`);
  const textMark = object(value.textMark, `${path}.textMark`);
  exact(textMark, ["keys", "expectedPages"], `${path}.textMark`);
  const pages = (input: unknown, pagePath: string): readonly (readonly string[])[] =>
    array(input, pagePath, (page, itemPath) => array(page, itemPath, text));
  return {
    containerIdHex: lowercaseHex(value.containerIdHex, `${path}.containerIdHex`, 25),
    pageItems: index(value.pageItems, `${path}.pageItems`),
    set: {
      entries: array(set.entries, `${path}.set.entries`, (input, entryPath) => {
        const entry = object(input, entryPath);
        exact(entry, ["name", "valueDigestHex"], entryPath);
        return {
          name: text(entry.name, `${entryPath}.name`),
          valueDigestHex: lowercaseHex(entry.valueDigestHex, `${entryPath}.valueDigestHex`, 32),
        };
      }),
      expectedPages: pages(set.expectedPages, `${path}.set.expectedPages`),
    },
    map: {
      keys: array(map.keys, `${path}.map.keys`, text),
      expectedPages: pages(map.expectedPages, `${path}.map.expectedPages`),
    },
    textMark: {
      keys: array(textMark.keys, `${path}.textMark.keys`, text),
      expectedPages: pages(textMark.expectedPages, `${path}.textMark.expectedPages`),
    },
    mutants: array(value.mutants, `${path}.mutants`, (item, itemPath) =>
      member(item, itemPath, [
        "javascriptUtf16",
        "insertionOrder",
        "cursorWithoutSelector",
      ] as const),
    ),
  };
}

function parsePageEncodingFixture(input: unknown): PageEncodingFixture {
  const path = "binding.pageEncoding";
  const value = object(input, path);
  exact(value, ["maximumBytes", "maximumValueBytes", "cases", "textRun", "mutants"], path);
  const maximumBytes = index(value.maximumBytes, `${path}.maximumBytes`);
  const maximumValueBytes = index(value.maximumValueBytes, `${path}.maximumValueBytes`);
  if (maximumBytes !== 262_144 || maximumValueBytes !== 196_608)
    throw new TypeError(`${path} limits differ from the registered production limits`);
  const cases = array(value.cases, `${path}.cases`, (input, casePath) => {
    const item = object(input, casePath);
    exact(
      item,
      [
        "name",
        "itemCount",
        "itemByte",
        "itemBytes",
        ...(item.lastItemBytes === undefined ? [] : ["lastItemBytes"]),
        "expectedItems",
        "expectedBytes",
        "continuation",
      ],
      casePath,
    );
    return {
      name: member(item.name, `${casePath}.name`, ["exact", "oneOver", "sixtyFourLarge"] as const),
      itemCount: index(item.itemCount, `${casePath}.itemCount`),
      itemByte: index(item.itemByte, `${casePath}.itemByte`),
      itemBytes: index(item.itemBytes, `${casePath}.itemBytes`),
      ...(item.lastItemBytes === undefined
        ? {}
        : { lastItemBytes: index(item.lastItemBytes, `${casePath}.lastItemBytes`) }),
      expectedItems: index(item.expectedItems, `${casePath}.expectedItems`),
      expectedBytes: index(item.expectedBytes, `${casePath}.expectedBytes`),
      continuation: booleanValue(item.continuation, `${casePath}.continuation`),
    };
  });
  const textRun = object(value.textRun, `${path}.textRun`);
  exact(
    textRun,
    ["text", "pageScalars", "expectedScalars", "expectedUtf8Bytes", "continuation"],
    `${path}.textRun`,
  );
  return {
    maximumBytes: 262_144,
    maximumValueBytes: 196_608,
    cases,
    textRun: {
      text: text(textRun.text, `${path}.textRun.text`),
      pageScalars: index(textRun.pageScalars, `${path}.textRun.pageScalars`),
      expectedScalars: index(textRun.expectedScalars, `${path}.textRun.expectedScalars`),
      expectedUtf8Bytes: index(textRun.expectedUtf8Bytes, `${path}.textRun.expectedUtf8Bytes`),
      continuation: booleanValue(textRun.continuation, `${path}.textRun.continuation`),
    },
    mutants: array(value.mutants, `${path}.mutants`, (v, p) =>
      member(v, p, ["itemCountOnly", "postWriteOverfull"] as const),
    ),
  };
}

function changeItemContainer(input: unknown, path: string): ChangeItemContainer {
  const value = object(input, path);
  exact(value, ["kind", "ref"], path);
  const kind = member(value.kind, `${path}.kind`, [
    "register",
    "count",
    "set",
    "map",
    "sequence",
    "text",
    "tree",
  ] as const);
  const ref = value.ref === null ? null : text(value.ref, `${path}.ref`);
  return { kind, ref };
}

function changeItemOrigin(input: unknown, path: string): ChangeItemOrigin {
  const value = object(input, path);
  const type = member(value.type, `${path}.type`, [
    "authoring",
    "import",
    "recovery",
    "restore",
    "baseline",
  ] as const);
  if (type === "baseline") {
    exact(value, ["type"], path);
    return { type };
  }
  if (type === "restore") {
    exact(value, ["type", "previousEpoch", "epoch"], path);
    return {
      type,
      previousEpoch: text(value.previousEpoch, `${path}.previousEpoch`),
      epoch: text(value.epoch, `${path}.epoch`),
    };
  }
  if (type === "recovery") {
    exact(value, ["type", "groupId", "action"], path);
    return {
      type,
      groupId: text(value.groupId, `${path}.groupId`),
      action: member(value.action, `${path}.action`, ["refusalRemove"] as const),
    };
  }
  const groupKind = member(value.groupKind, `${path}.groupKind`, [
    "ordinary",
    "visibility",
  ] as const);
  if (groupKind === "ordinary") {
    exact(value, ["type", "groupKind", "groupId"], path);
    return { type, groupKind, groupId: text(value.groupId, `${path}.groupId`) };
  }
  exact(value, ["type", "groupKind", "groupId", "targetGroupId", "visible"], path);
  return {
    type,
    groupKind,
    groupId: text(value.groupId, `${path}.groupId`),
    targetGroupId: text(value.targetGroupId, `${path}.targetGroupId`),
    visible: booleanValue(value.visible, `${path}.visible`),
  };
}

function changeKeyedEntry(input: unknown, path: string): ChangeMapEntry {
  const value = object(input, path);
  exact(value, ["key", "operationId", "value"], path);
  return {
    key: stringValue(value.key, `${path}.key`),
    operationId: text(value.operationId, `${path}.operationId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function changeTreeEntryValue(input: unknown, path: string): ChangeTreeEntry {
  const value = object(input, path);
  exact(value, ["id", "parentNodeId", "positionId", "value"], path);
  return {
    id: text(value.id, `${path}.id`),
    parentNodeId:
      value.parentNodeId === null ? null : text(value.parentNodeId, `${path}.parentNodeId`),
    positionId: text(value.positionId, `${path}.positionId`),
    value: canonical(value.value, `${path}.value`),
  };
}

function changeNullableInput<Output>(
  input: unknown,
  path: string,
  map: (input: unknown, path: string) => Output,
): Output | null {
  return input === null ? null : map(input, path);
}

function changeIdStrings(input: unknown, path: string): string[] {
  return array(input, path, (id, idPath) => text(id, idPath));
}

function parseEncodableChangeItem(input: unknown, path: string): EncodableChangeItem {
  const value = object(input, path);
  const type = member(value.type, `${path}.type`, [
    "reset",
    "register",
    "count",
    "set",
    "map",
    "sequence",
    "text",
    "textMark",
    "tree",
    "container",
  ] as const);
  const baseKeys = ["type", "version", "isLast", "origin", "container", "owners"];
  const base = {
    version: text(value.version, `${path}.version`),
    isLast: booleanValue(value.isLast, `${path}.isLast`),
    origin: changeItemOrigin(value.origin, `${path}.origin`),
    container: changeItemContainer(value.container, `${path}.container`),
    owners: array(value.owners, `${path}.owners`, changeItemContainer),
  };
  switch (type) {
    case "reset":
      exact(value, baseKeys, path);
      return { ...base, type };
    case "register":
      exact(value, [...baseKeys, "value"], path);
      return {
        ...base,
        type,
        value: changeNullableInput(value.value, `${path}.value`, (input, entryPath) => {
          const entry = object(input, entryPath);
          exact(entry, ["operationId", "value"], entryPath);
          return {
            operationId: text(entry.operationId, `${entryPath}.operationId`),
            value: canonical(entry.value, `${entryPath}.value`),
          };
        }),
      };
    case "count":
      exact(value, [...baseKeys, "value"], path);
      return { ...base, type, value: text(value.value, `${path}.value`) };
    case "set":
      exact(value, [...baseKeys, "value", "present"], path);
      return {
        ...base,
        type,
        value: canonical(value.value, `${path}.value`),
        present: booleanValue(value.present, `${path}.present`),
      };
    case "map":
      exact(value, [...baseKeys, "key", "value"], path);
      return {
        ...base,
        type,
        key: stringValue(value.key, `${path}.key`),
        value: changeNullableInput(value.value, `${path}.value`, changeKeyedEntry),
      };
    case "sequence":
      exact(value, [...baseKeys, "left", "right", "removed", "values"], path);
      return {
        ...base,
        type,
        left: changeNullableInput(value.left, `${path}.left`, text),
        right: changeNullableInput(value.right, `${path}.right`, text),
        removed: changeIdStrings(value.removed, `${path}.removed`),
        values: array(value.values, `${path}.values`, (input, entryPath) => {
          const entry = object(input, entryPath);
          exact(entry, ["id", "positionId", "value"], entryPath);
          return {
            id: text(entry.id, `${entryPath}.id`),
            positionId: text(entry.positionId, `${entryPath}.positionId`),
            value: canonical(entry.value, `${entryPath}.value`),
          };
        }),
      };
    case "text":
      exact(value, [...baseKeys, "left", "right", "removed", "values"], path);
      return {
        ...base,
        type,
        left: changeNullableInput(value.left, `${path}.left`, text),
        right: changeNullableInput(value.right, `${path}.right`, text),
        removed: changeIdStrings(value.removed, `${path}.removed`),
        values: array(value.values, `${path}.values`, (input, entryPath) => {
          const entry = object(input, entryPath);
          exact(entry, ["text", "scalarIds"], entryPath);
          return {
            text: text(entry.text, `${entryPath}.text`),
            scalarIds: changeIdStrings(entry.scalarIds, `${entryPath}.scalarIds`),
          };
        }),
      };
    case "textMark":
      exact(value, [...baseKeys, "key", "scalarIds", "value"], path);
      return {
        ...base,
        type,
        key: stringValue(value.key, `${path}.key`),
        scalarIds: changeIdStrings(value.scalarIds, `${path}.scalarIds`),
        value: changeNullableInput(value.value, `${path}.value`, changeKeyedEntry),
      };
    case "tree":
      exact(value, [...baseKeys, "nodeId", "previous", "value"], path);
      return {
        ...base,
        type,
        nodeId: text(value.nodeId, `${path}.nodeId`),
        previous: changeNullableInput(value.previous, `${path}.previous`, changeTreeEntryValue),
        value: changeNullableInput(value.value, `${path}.value`, changeTreeEntryValue),
      };
    case "container":
      exact(value, [...baseKeys, "state"], path);
      return {
        ...base,
        type,
        state: member(value.state, `${path}.state`, ["active", "dormant"] as const),
      };
  }
}

function parseChangeFixture(input: unknown): ChangeFixture {
  const path = "binding.change";
  const value = object(input, path);
  exact(
    value,
    [
      "fieldLineage",
      "replicaId",
      "cursorKey",
      "lineageHash",
      "cursorVectors",
      "limits",
      "actions",
      "ownerDepthCases",
      "itemEncoding",
      "overflowCases",
      "retentionCases",
      "lifecycle",
      "baseline",
      "authorResultBeforeCallback",
    ],
    path,
  );
  const cursorVectors = array(value.cursorVectors, `${path}.cursorVectors`, (input, vectorPath) => {
    const vector = object(input, vectorPath);
    exact(vector, ["name", "phase", "version", "ordinal", "materializedKey", "cursor"], vectorPath);
    return {
      name: text(vector.name, `${vectorPath}.name`),
      phase: member(vector.phase, `${vectorPath}.phase`, ["baseline", "steady"] as const),
      version: text(vector.version, `${vectorPath}.version`),
      ordinal: index(vector.ordinal, `${vectorPath}.ordinal`),
      materializedKey: lowercaseHex(vector.materializedKey, `${vectorPath}.materializedKey`),
      cursor: text(vector.cursor, `${vectorPath}.cursor`),
    };
  });
  const limits = object(value.limits, `${path}.limits`);
  exact(
    limits,
    [
      "pageItems",
      "versionItems",
      "versionBytes",
      "retainedVersions",
      "retainedBytes",
      "ownerDepth",
      "cursorBytes",
    ],
    `${path}.limits`,
  );
  const actions = array(value.actions, `${path}.actions`, (input, actionPath) => {
    const action = object(input, actionPath);
    exact(action, ["name", "source", "operation", "wins"], actionPath, [
      "groupKind",
      "groupId",
      "targetGroupId",
      "visible",
      "previousEpoch",
      "epoch",
    ]);
    return {
      name: text(action.name, `${actionPath}.name`),
      source: member(action.source, `${actionPath}.source`, [
        "authoring",
        "import",
        "recovery",
        "restore",
      ] as const),
      ...(action.groupKind === undefined
        ? {}
        : {
            groupKind: member(action.groupKind, `${actionPath}.groupKind`, [
              "ordinary",
              "visibility",
            ] as const),
          }),
      ...(action.groupId === undefined
        ? {}
        : { groupId: text(action.groupId, `${actionPath}.groupId`) }),
      ...(action.targetGroupId === undefined
        ? {}
        : { targetGroupId: text(action.targetGroupId, `${actionPath}.targetGroupId`) }),
      ...(action.visible === undefined
        ? {}
        : { visible: booleanValue(action.visible, `${actionPath}.visible`) }),
      ...(action.previousEpoch === undefined
        ? {}
        : { previousEpoch: text(action.previousEpoch, `${actionPath}.previousEpoch`) }),
      ...(action.epoch === undefined ? {} : { epoch: text(action.epoch, `${actionPath}.epoch`) }),
      operation: member(action.operation, `${actionPath}.operation`, [
        "register",
        "count",
        "set",
        "map",
        "sequenceInsert",
        "sequenceMove",
        "sequenceRetract",
        "textAndMark",
        "textRetract",
        "markRetract",
        "treeInsert",
        "treeMove",
        "treeRetract",
        "containerActivate",
        "containerDeactivate",
        "reset",
      ] as const),
      wins: booleanValue(action.wins, `${actionPath}.wins`),
    };
  });
  const ownerDepthCases = array(
    value.ownerDepthCases,
    `${path}.ownerDepthCases`,
    (input, casePath) => {
      const item = object(input, casePath);
      exact(item, ["depth", "outcome"], casePath);
      return {
        depth: index(item.depth, `${casePath}.depth`),
        outcome: member(item.outcome, `${casePath}.outcome`, [
          "accepted",
          "limitExceeded",
        ] as const),
      };
    },
  );
  const itemEncodingValue = object(value.itemEncoding, `${path}.itemEncoding`);
  exact(itemEncodingValue, ["actors", "vectors"], `${path}.itemEncoding`);
  const actorsValue = object(itemEncodingValue.actors, `${path}.itemEncoding.actors`);
  const itemEncoding = {
    actors: Object.fromEntries(
      Object.entries(actorsValue).map(([label, hex]) => [
        label,
        lowercaseHex(hex, `${path}.itemEncoding.actors.${label}`, 16),
      ]),
    ),
    vectors: array(
      itemEncodingValue.vectors,
      `${path}.itemEncoding.vectors`,
      (input, vectorPath) => {
        const vector = object(input, vectorPath);
        exact(vector, ["name", "item", "bytesHex", "byteLength"], vectorPath);
        return {
          name: text(vector.name, `${vectorPath}.name`),
          item: parseEncodableChangeItem(vector.item, `${vectorPath}.item`),
          bytesHex: lowercaseHex(vector.bytesHex, `${vectorPath}.bytesHex`),
          byteLength: index(vector.byteLength, `${vectorPath}.byteLength`),
        };
      },
    ),
  };
  const overflowCases = array(value.overflowCases, `${path}.overflowCases`, (input, casePath) => {
    const item = object(input, casePath);
    exact(item, ["mode", "outcome"], casePath, ["count", "totalBytes"]);
    return {
      mode: member(item.mode, `${casePath}.mode`, [
        "itemLimit",
        "overItemLimit",
        "byteLimit",
        "overByteLimit",
      ] as const),
      ...(item.count === undefined ? {} : { count: index(item.count, `${casePath}.count`) }),
      ...(item.totalBytes === undefined
        ? {}
        : { totalBytes: index(item.totalBytes, `${casePath}.totalBytes`) }),
      outcome: member(item.outcome, `${casePath}.outcome`, ["items", "reset"] as const),
    };
  });
  const retentionCases = array(
    value.retentionCases,
    `${path}.retentionCases`,
    (input, casePath) => {
      const item = object(input, casePath);
      exact(item, ["mode", "versions", "floor"], casePath, ["totalBytes"]);
      return {
        mode: member(item.mode, `${casePath}.mode`, [
          "atBothLimits",
          "overVersionLimit",
          "overByteLimit",
          "singleOversizedVersion",
        ] as const),
        versions: index(item.versions, `${casePath}.versions`),
        ...(item.totalBytes === undefined
          ? {}
          : { totalBytes: index(item.totalBytes, `${casePath}.totalBytes`) }),
        floor: text(item.floor, `${casePath}.floor`),
      };
    },
  );
  const baseline = object(value.baseline, `${path}.baseline`);
  exact(baseline, ["highWater", "stableKeys", "writesDuringScan", "pageItems"], `${path}.baseline`);
  return {
    fieldLineage: text(value.fieldLineage, `${path}.fieldLineage`),
    replicaId: lowercaseHex(value.replicaId, `${path}.replicaId`, 16),
    cursorKey: lowercaseHex(value.cursorKey, `${path}.cursorKey`, 32),
    lineageHash: lowercaseHex(value.lineageHash, `${path}.lineageHash`, 32),
    cursorVectors,
    limits: {
      pageItems: index(limits.pageItems, `${path}.limits.pageItems`),
      versionItems: index(limits.versionItems, `${path}.limits.versionItems`),
      versionBytes: index(limits.versionBytes, `${path}.limits.versionBytes`),
      retainedVersions: index(limits.retainedVersions, `${path}.limits.retainedVersions`),
      retainedBytes: index(limits.retainedBytes, `${path}.limits.retainedBytes`),
      ownerDepth: index(limits.ownerDepth, `${path}.limits.ownerDepth`),
      cursorBytes: index(limits.cursorBytes, `${path}.limits.cursorBytes`),
    },
    actions,
    ownerDepthCases,
    itemEncoding,
    overflowCases,
    retentionCases,
    lifecycle: array(value.lifecycle, `${path}.lifecycle`, (item, itemPath) =>
      member(item, itemPath, [
        "coalesced",
        "unsubscribed",
        "suspended",
        "reopen",
        "restore",
      ] as const),
    ),
    baseline: {
      highWater: text(baseline.highWater, `${path}.baseline.highWater`),
      stableKeys: index(baseline.stableKeys, `${path}.baseline.stableKeys`),
      writesDuringScan: index(baseline.writesDuringScan, `${path}.baseline.writesDuringScan`),
      pageItems: index(baseline.pageItems, `${path}.baseline.pageItems`),
    },
    authorResultBeforeCallback: booleanValue(
      value.authorResultBeforeCallback,
      `${path}.authorResultBeforeCallback`,
    ),
  };
}

export function parseBindingFixture(input: unknown): BindingFixture {
  const value = object(input, "binding");
  exact(
    value,
    [
      "format",
      "candidateClaims",
      "groupRejectionCodes",
      "surface",
      "name",
      "sources",
      "expected",
      "recovery",
      "position",
      "groupToken",
      "identityToken",
      "listOrder",
      "pageEncoding",
      "change",
    ],
    "binding",
  );
  if (value.format !== "convex-crdt-binding/v5")
    throw new TypeError("binding.format is unsupported");
  const groupRejectionCodes = array(
    value.groupRejectionCodes,
    "binding.groupRejectionCodes",
    groupRejectionCode,
  );
  if (
    groupRejectionCodes.length !== GROUP_REJECTION_CODES.length ||
    groupRejectionCodes.some((code, index) => code !== GROUP_REJECTION_CODES[index])
  ) {
    throw new TypeError("binding.groupRejectionCodes must contain the exact closed vocabulary");
  }
  const surfaceValue = object(value.surface, "binding.surface");
  exact(surfaceValue, Object.keys(BINDING_SURFACE), "binding.surface");
  const surface = Object.fromEntries(
    Object.entries(BINDING_SURFACE).map(([name, expected]) => {
      const actual = array(surfaceValue[name], `binding.surface.${name}`, text);
      if (JSON.stringify(actual) !== JSON.stringify(expected))
        throw new TypeError(`binding.surface.${name} must contain the exact direct method set`);
      return [name, actual];
    }),
  ) as unknown as BindingSurface;
  const sources = array(value.sources, "binding.sources", (input, path) => {
    const source = object(input, path);
    exact(source, ["id", "field", "epoch", "path", "containerId"], path, ["delivery"]);
    return {
      id: text(source.id, `${path}.id`),
      field: text(source.field, `${path}.field`),
      epoch: text(source.epoch, `${path}.epoch`),
      path: text(source.path, `${path}.path`),
      containerId: text(source.containerId, `${path}.containerId`),
      ...(source.delivery === undefined
        ? {}
        : { delivery: array(source.delivery, `${path}.delivery`, text) }),
    };
  });
  if (new Set(sources.map(({ id }) => id)).size !== sources.length)
    throw new TypeError("binding.sources contains duplicate ids");
  const expected = object(value.expected, "binding.expected");
  exact(
    expected,
    [
      "register",
      "count",
      "set",
      "map",
      "sequence",
      "hiddenSequence",
      "text",
      "marks",
      "tree",
      "hiddenTree",
      "cycleTree",
      "container",
      "prefixContainer",
    ],
    "binding.expected",
  );
  const register = object(expected.register, "binding.expected.register");
  exact(register, ["entry"], "binding.expected.register");
  const count = object(expected.count, "binding.expected.count");
  exact(count, ["value"], "binding.expected.count");
  const set = object(expected.set, "binding.expected.set");
  exact(set, ["values"], "binding.expected.set");
  const map = object(expected.map, "binding.expected.map");
  exact(map, ["entries"], "binding.expected.map");
  const sequence = object(expected.sequence, "binding.expected.sequence");
  exact(sequence, ["entries", "captures", "locates"], "binding.expected.sequence");
  const hiddenSequence = object(expected.hiddenSequence, "binding.expected.hiddenSequence");
  exact(hiddenSequence, ["entries", "captures", "locates"], "binding.expected.hiddenSequence");
  const textExpected = object(expected.text, "binding.expected.text");
  exact(textExpected, ["runs", "gets", "absent", "captures", "locates"], "binding.expected.text");
  const marks = object(expected.marks, "binding.expected.marks");
  exact(marks, ["scalarId", "entries"], "binding.expected.marks");
  const tree = object(expected.tree, "binding.expected.tree");
  exact(tree, ["roots", "parent", "children", "captures", "locates"], "binding.expected.tree");
  const hiddenTree = object(expected.hiddenTree, "binding.expected.hiddenTree");
  exact(
    hiddenTree,
    ["parent", "children", "losingPosition", "locatedIndex"],
    "binding.expected.hiddenTree",
  );
  const cycleTree = object(expected.cycleTree, "binding.expected.cycleTree");
  exact(
    cycleTree,
    ["parent", "children", "suppressedPosition", "locatedIndex"],
    "binding.expected.cycleTree",
  );
  const container = object(expected.container, "binding.expected.container");
  exact(container, ["active", "dormant", "unknown"], "binding.expected.container");
  const prefixContainer = object(expected.prefixContainer, "binding.expected.prefixContainer");
  exact(prefixContainer, ["active", "dormant", "unknown"], "binding.expected.prefixContainer");
  const recovery = object(value.recovery, "binding.recovery");
  exact(
    recovery,
    [
      "field",
      "epoch",
      "actor",
      "groups",
      "transientCause",
      "terminalCause",
      "terminalCodeSamples",
      "localWriteCause",
      "refusalOrder",
      "materialized",
      "incomparableOrder",
    ],
    "binding.recovery",
  );
  const groups = array(recovery.groups, "binding.recovery.groups", (input, path) => {
    const group = object(input, path);
    exact(group, ["id", "dependencies", "bytes", "value"], path);
    return {
      id: text(group.id, `${path}.id`),
      dependencies: array(group.dependencies, `${path}.dependencies`, text),
      bytes: text(group.bytes, `${path}.bytes`),
      value: text(group.value, `${path}.value`),
    };
  });
  const groupIds = new Set(groups.map(({ id }) => id));
  if (groupIds.size !== groups.length)
    throw new TypeError("binding.recovery.groups has duplicates");
  for (const group of groups) {
    if (new Set(group.dependencies).size !== group.dependencies.length)
      throw new TypeError(`binding.recovery group ${group.id} has duplicate dependencies`);
    if (group.dependencies.some((id) => !groupIds.has(id)))
      throw new TypeError(`binding.recovery group ${group.id} has unknown dependency`);
  }
  const refusalOrder = array(recovery.refusalOrder, "binding.recovery.refusalOrder", text);
  if (new Set(refusalOrder).size !== refusalOrder.length)
    throw new TypeError("binding.recovery.refusalOrder has duplicates");
  if (refusalOrder.some((id) => !groupIds.has(id)))
    throw new TypeError("binding.recovery.refusalOrder has unknown group");
  const incomparableRaw = object(recovery.incomparableOrder, "binding.recovery.incomparableOrder");
  exact(
    incomparableRaw,
    ["groups", "terminalIds", "expected"],
    "binding.recovery.incomparableOrder",
  );
  const incomparableGroups = array(
    incomparableRaw.groups,
    "binding.recovery.incomparableOrder.groups",
    (input, path) => {
      const group = object(input, path);
      exact(group, ["id", "dependencies", "bytes", "value"], path);
      return {
        id: text(group.id, `${path}.id`),
        dependencies: array(group.dependencies, `${path}.dependencies`, text),
        bytes: text(group.bytes, `${path}.bytes`),
        value: text(group.value, `${path}.value`),
      };
    },
  );
  const incomparableIds = new Set(incomparableGroups.map(({ id }) => id));
  const incomparableTerminal = array(
    incomparableRaw.terminalIds,
    "binding.recovery.incomparableOrder.terminalIds",
    text,
  );
  const incomparableExpected = array(
    incomparableRaw.expected,
    "binding.recovery.incomparableOrder.expected",
    text,
  );
  if (new Set(incomparableExpected).size !== incomparableExpected.length)
    throw new TypeError("binding.recovery.incomparableOrder.expected has duplicates");
  for (const id of [...incomparableTerminal, ...incomparableExpected])
    if (!incomparableIds.has(id))
      throw new TypeError("binding.recovery.incomparableOrder names an unknown group");
  // A fixture whose expectation matches authoring order backwards cannot tell a correct
  // implementation from one sorting by insertion, which is the whole point of this section.
  const reversedAuthoring = incomparableGroups.map(({ id }) => id).reverse();
  if (incomparableExpected.every((id, index) => id === reversedAuthoring[index]))
    throw new TypeError("binding.recovery.incomparableOrder.expected does not discriminate");
  const materialized = array(recovery.materialized, "binding.recovery.materialized", stringValue);
  const terminalCodeSamples = array(
    recovery.terminalCodeSamples,
    "binding.recovery.terminalCodeSamples",
    groupRejectionCode,
  );
  if (
    terminalCodeSamples.length !== 3 ||
    terminalCodeSamples[0] !== "limitExceeded" ||
    terminalCodeSamples[1] !== "invalidGroup" ||
    terminalCodeSamples[2] !== "staleEpoch"
  ) {
    throw new TypeError(
      "binding.recovery.terminalCodeSamples must distinguish limitExceeded, invalidGroup, and staleEpoch",
    );
  }
  if (
    materialized.length !== groups.length ||
    materialized.some((candidate, index) => candidate !== groups[index]?.value)
  )
    throw new TypeError("binding.recovery.materialized must match authored group values");
  const candidateClaims = array(value.candidateClaims, "binding.candidateClaims", text);
  if (JSON.stringify(candidateClaims) !== JSON.stringify(BINDING_CLAIMS))
    throw new TypeError("binding.candidateClaims must contain the exact reviewed claims");
  return {
    format: "convex-crdt-binding/v5",
    candidateClaims,
    groupRejectionCodes,
    surface,
    name: text(value.name, "binding.name"),
    sources,
    expected: {
      register: { entry: registerEntry(register.entry, "binding.expected.register.entry") },
      count: { value: text(count.value, "binding.expected.count.value") },
      set: { values: array(set.values, "binding.expected.set.values", canonical) },
      map: { entries: array(map.entries, "binding.expected.map.entries", mapEntry) },
      sequence: {
        entries: array(sequence.entries, "binding.expected.sequence.entries", sequenceEntry),
        captures: array(sequence.captures, "binding.expected.sequence.captures", nullableText),
        locates: array(sequence.locates, "binding.expected.sequence.locates", anchorExpected),
      },
      hiddenSequence: {
        entries: array(
          hiddenSequence.entries,
          "binding.expected.hiddenSequence.entries",
          sequenceEntry,
        ),
        captures: array(
          hiddenSequence.captures,
          "binding.expected.hiddenSequence.captures",
          nullableText,
        ),
        locates: array(
          hiddenSequence.locates,
          "binding.expected.hiddenSequence.locates",
          anchorExpected,
        ),
      },
      text: {
        runs: array(textExpected.runs, "binding.expected.text.runs", textRun),
        gets: array(textExpected.gets, "binding.expected.text.gets", textScalar),
        absent: text(textExpected.absent, "binding.expected.text.absent"),
        captures: array(textExpected.captures, "binding.expected.text.captures", nullableText),
        locates: array(textExpected.locates, "binding.expected.text.locates", anchorExpected),
      },
      marks: {
        scalarId: text(marks.scalarId, "binding.expected.marks.scalarId"),
        entries: array(marks.entries, "binding.expected.marks.entries", textMark),
      },
      tree: {
        roots: array(tree.roots, "binding.expected.tree.roots", treeEntry),
        parent: text(tree.parent, "binding.expected.tree.parent"),
        children: array(tree.children, "binding.expected.tree.children", treeEntry),
        captures: array(tree.captures, "binding.expected.tree.captures", nullableText),
        locates: array(tree.locates, "binding.expected.tree.locates", anchorExpected),
      },
      hiddenTree: {
        parent: text(hiddenTree.parent, "binding.expected.hiddenTree.parent"),
        children: array(hiddenTree.children, "binding.expected.hiddenTree.children", text),
        losingPosition: text(
          hiddenTree.losingPosition,
          "binding.expected.hiddenTree.losingPosition",
        ),
        locatedIndex: index(hiddenTree.locatedIndex, "binding.expected.hiddenTree.locatedIndex"),
      },
      cycleTree: {
        parent: text(cycleTree.parent, "binding.expected.cycleTree.parent"),
        children: array(cycleTree.children, "binding.expected.cycleTree.children", text),
        suppressedPosition: text(
          cycleTree.suppressedPosition,
          "binding.expected.cycleTree.suppressedPosition",
        ),
        locatedIndex: index(cycleTree.locatedIndex, "binding.expected.cycleTree.locatedIndex"),
      },
      container: {
        active: containerExpected(
          container.active,
          "binding.expected.container.active",
          true,
        ) as ContainerExpected & { state: "active" },
        dormant: containerExpected(
          container.dormant,
          "binding.expected.container.dormant",
          true,
        ) as ContainerExpected & { state: "dormant" },
        unknown: containerExpected(container.unknown, "binding.expected.container.unknown", false),
      },
      prefixContainer: {
        active: containerExpected(
          prefixContainer.active,
          "binding.expected.prefixContainer.active",
          true,
        ) as ContainerExpected & { state: "active" },
        dormant: containerExpected(
          prefixContainer.dormant,
          "binding.expected.prefixContainer.dormant",
          true,
        ) as ContainerExpected & { state: "dormant" },
        unknown: containerExpected(
          prefixContainer.unknown,
          "binding.expected.prefixContainer.unknown",
          false,
        ),
      },
    },
    recovery: {
      field: text(recovery.field, "binding.recovery.field"),
      epoch: text(recovery.epoch, "binding.recovery.epoch"),
      actor: text(recovery.actor, "binding.recovery.actor"),
      groups,
      transientCause: cause(recovery.transientCause, "binding.recovery.transientCause"),
      terminalCause: cause(recovery.terminalCause, "binding.recovery.terminalCause"),
      terminalCodeSamples,
      localWriteCause: cause(recovery.localWriteCause, "binding.recovery.localWriteCause"),
      refusalOrder,
      materialized,
      incomparableOrder: {
        groups: incomparableGroups,
        terminalIds: incomparableTerminal,
        expected: incomparableExpected,
      },
    },
    position: parsePositionFixture(value.position),
    groupToken: parseGroupTokenFixture(value.groupToken),
    identityToken: parseIdentityTokenFixture(value.identityToken),
    listOrder: parseListOrderFixture(value.listOrder),
    pageEncoding: parsePageEncodingFixture(value.pageEncoding),
    change: parseChangeFixture(value.change),
  };
}

type PositionKind = "sequence" | "text" | "tree";
export type TestPosition = Readonly<{
  field: string;
  epoch: string;
  containerId: string;
  kind: PositionKind;
  id: string | null;
  parentNodeId?: string | null;
}>;

export type PositionTokenValue = Readonly<{
  fieldLineageKeyHex: string;
  epoch: bigint;
  container: Readonly<{ type: "root" }> | Readonly<{ type: "dynamic"; operationIdHex: string }>;
  kind: PositionKind;
  parentNodeIdHex?: string | null;
  affinity: "left" | "right";
  anchor:
    | Readonly<{ type: "start" | "end" }>
    | Readonly<{ type: "position" | "scalar"; idHex: string }>;
}>;

const POSITION_TOKEN_DOMAIN = new TextEncoder().encode("convex-crdt/position/v1\0");
const POSITION_TOKEN_MAX_BYTES = 160;
const POSITION_KIND_TAG: Readonly<Record<PositionKind, number>> = {
  sequence: 4,
  text: 5,
  tree: 6,
};

function positionConcat(parts: readonly Uint8Array[]): Uint8Array {
  const output = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    output.set(part, offset);
    offset += part.length;
  }
  return output;
}

function positionU64(value: bigint): Uint8Array {
  if (value < 0n || value > (1n << 64n) - 1n) throw new TypeError("position epoch is not u64");
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, value);
  return output;
}

function positionU16(value: number): Uint8Array {
  if (!Number.isSafeInteger(value) || value < 0 || value > 0xffff)
    throw new TypeError("value is not u16");
  const output = new Uint8Array(2);
  new DataView(output.buffer).setUint16(0, value);
  return output;
}

function positionView(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

function positionFixedHex(value: string, bytes: number, path: string): Uint8Array {
  if (!new RegExp(`^[0-9a-f]{${bytes * 2}}$`).test(value)) {
    throw new TypeError(`${path} must be ${bytes} lowercase bytes`);
  }
  const output = Uint8Array.from(value.match(/../g)!, (pair) => Number.parseInt(pair, 16));
  if (output.slice(0, 16).every((byte) => byte === 0))
    throw new TypeError(`${path} has zero actor`);
  return output;
}

function changeFixedHex(value: string, bytes: number, path: string): Uint8Array {
  if (!new RegExp(`^[0-9a-f]{${bytes * 2}}$`).test(value)) {
    throw new TypeError(`${path} must be ${bytes} lowercase bytes`);
  }
  return Uint8Array.from(value.match(/../g)!, (pair) => Number.parseInt(pair, 16));
}

function positionValidate(value: PositionTokenValue): void {
  changeFixedHex(value.fieldLineageKeyHex, 32, "position field lineage key");
  positionU64(value.epoch);
  if (value.container.type === "dynamic")
    positionFixedHex(value.container.operationIdHex, 25, "position container id");
  if (value.kind === "tree") {
    if (value.parentNodeIdHex !== null && value.parentNodeIdHex !== undefined)
      positionFixedHex(value.parentNodeIdHex, 25, "position tree parent");
  } else if (value.parentNodeIdHex !== undefined) {
    throw new TypeError("non-tree position carries a parent");
  }
  if (value.affinity === "left" && value.anchor.type === "end")
    throw new TypeError("left position cannot use absolute end");
  if (value.affinity === "right" && value.anchor.type === "start")
    throw new TypeError("right position cannot use absolute start");
  if (value.anchor.type === "position") {
    if (value.kind === "text") throw new TypeError("text position requires a scalar anchor");
    positionFixedHex(value.anchor.idHex, 25, "position anchor");
  } else if (value.anchor.type === "scalar") {
    if (value.kind !== "text") throw new TypeError("non-text position cannot use a scalar anchor");
    positionFixedHex(value.anchor.idHex, 27, "position scalar anchor");
  }
}

export function encodePositionTokenV1(value: PositionTokenValue): Uint8Array {
  positionValidate(value);
  const container =
    value.container.type === "root"
      ? new Uint8Array([0])
      : positionConcat([
          new Uint8Array([1]),
          positionFixedHex(value.container.operationIdHex, 25, "position container id"),
        ]);
  const parent =
    value.kind !== "tree"
      ? new Uint8Array()
      : value.parentNodeIdHex === null || value.parentNodeIdHex === undefined
        ? new Uint8Array([0])
        : positionConcat([
            new Uint8Array([1]),
            positionFixedHex(value.parentNodeIdHex, 25, "position tree parent"),
          ]);
  const anchor =
    value.anchor.type === "start"
      ? new Uint8Array([0])
      : value.anchor.type === "end"
        ? new Uint8Array([1])
        : positionConcat([
            new Uint8Array([value.anchor.type === "position" ? 2 : 3]),
            positionFixedHex(
              "idHex" in value.anchor ? value.anchor.idHex : "",
              value.anchor.type === "position" ? 25 : 27,
              "position anchor",
            ),
          ]);
  const bytes = positionConcat([
    POSITION_TOKEN_DOMAIN,
    changeFixedHex(value.fieldLineageKeyHex, 32, "position field lineage key"),
    positionU64(value.epoch),
    container,
    new Uint8Array([POSITION_KIND_TAG[value.kind]]),
    parent,
    new Uint8Array([value.affinity === "left" ? 0 : 1]),
    anchor,
  ]);
  if (bytes.length > POSITION_TOKEN_MAX_BYTES) throw new TypeError("position token is too long");
  return bytes;
}

export function decodePositionTokenV1(bytes: Uint8Array): PositionTokenValue {
  const owned = bytes.slice();
  if (owned.length > POSITION_TOKEN_MAX_BYTES) throw new TypeError("position token is too long");
  let offset = 0;
  const take = (length: number): Uint8Array => {
    if (length > owned.length - offset) throw new TypeError("position token is truncated");
    const result = owned.slice(offset, offset + length);
    offset += length;
    return result;
  };
  const byte = (): number => take(1)[0]!;
  const domain = take(POSITION_TOKEN_DOMAIN.length);
  if (!domain.every((value, index) => value === POSITION_TOKEN_DOMAIN[index]))
    throw new TypeError("position token has unsupported version");
  const fieldLineageKeyHex = writerHex(take(32));
  const epoch = positionView(take(8)).getBigUint64(0);
  const containerTag = byte();
  const container: PositionTokenValue["container"] =
    containerTag === 0
      ? { type: "root" }
      : containerTag === 1
        ? { type: "dynamic", operationIdHex: writerHex(take(25)) }
        : (() => {
            throw new TypeError("position container tag is unknown");
          })();
  const kindTag = byte();
  const kind =
    kindTag === 4 ? "sequence" : kindTag === 5 ? "text" : kindTag === 6 ? "tree" : undefined;
  if (kind === undefined) throw new TypeError("position kind is unknown");
  let parentNodeIdHex: string | null | undefined;
  if (kind === "tree") {
    const parentTag = byte();
    if (parentTag === 0) parentNodeIdHex = null;
    else if (parentTag === 1) parentNodeIdHex = writerHex(take(25));
    else throw new TypeError("position tree parent tag is unknown");
  }
  const affinityTag = byte();
  if (affinityTag > 1) throw new TypeError("position affinity is unknown");
  const affinity = affinityTag === 0 ? "left" : "right";
  const anchorTag = byte();
  const anchor: PositionTokenValue["anchor"] =
    anchorTag === 0
      ? { type: "start" }
      : anchorTag === 1
        ? { type: "end" }
        : anchorTag === 2
          ? { type: "position", idHex: writerHex(take(25)) }
          : anchorTag === 3
            ? { type: "scalar", idHex: writerHex(take(27)) }
            : (() => {
                throw new TypeError("position anchor tag is unknown");
              })();
  if (offset !== owned.length) throw new TypeError("position token has trailing bytes");
  const result: PositionTokenValue = {
    fieldLineageKeyHex,
    epoch,
    container,
    kind,
    ...(kind === "tree" ? { parentNodeIdHex: parentNodeIdHex ?? null } : {}),
    affinity,
    anchor,
  };
  positionValidate(result);
  return result;
}

export function positionVectorValue(
  fixture: PositionFixture,
  vector: PositionVector,
): PositionTokenValue {
  const id = (name: NonNullable<PositionVector["anchorId"]>): string => {
    if (name === "operationA") return fixture.operationA;
    if (name === "operationB") return fixture.operationB;
    return `${fixture.operationA}0001`;
  };
  const anchor: PositionTokenValue["anchor"] =
    vector.anchor === "start" || vector.anchor === "end"
      ? { type: vector.anchor }
      : { type: vector.anchor, idHex: id(vector.anchorId!) };
  return {
    fieldLineageKeyHex: fixture.fieldLineageKeyHex,
    epoch: BigInt(fixture.epoch),
    container:
      vector.container === "root"
        ? { type: "root" }
        : { type: "dynamic", operationIdHex: fixture.operationA },
    kind: vector.kind,
    ...(vector.kind === "tree"
      ? { parentNodeIdHex: vector.parent === null ? null : fixture.operationB }
      : {}),
    affinity: vector.affinity,
    anchor,
  };
}

export function locateHistoricalAnchor(input: {
  affinity: "left" | "right";
  visibleBefore: number;
  emits: boolean;
}): number {
  return input.visibleBefore + (input.affinity === "left" && input.emits ? 1 : 0);
}

export function validatePositionScope(
  value: PositionTokenValue,
  expected: Readonly<{
    fieldLineageKeyHex: string;
    epoch: bigint;
    container: PositionTokenValue["container"];
    kind: PositionKind;
    parentNodeIdHex?: string | null;
  }>,
): void {
  if (value.fieldLineageKeyHex !== expected.fieldLineageKeyHex)
    throw new TypeError("position lineage differs");
  if (value.epoch !== expected.epoch) throw new TypeError("position epoch differs");
  if (JSON.stringify(value.container) !== JSON.stringify(expected.container))
    throw new TypeError("position container differs");
  if (value.kind !== expected.kind) throw new TypeError("position kind differs");
  if ((value.parentNodeIdHex ?? null) !== (expected.parentNodeIdHex ?? null))
    throw new TypeError("position tree parent differs");
}

const tokenKey = (prefix: "ci1" | "cg1" | "cp1" | "cs1", bytes: Uint8Array): string =>
  `${prefix}_${Buffer.from(bytes).toString("base64url")}`;

export type PublicIdentityWrapper = Readonly<{ bytes: ArrayBuffer; key: string }>;

export const wrapIdentityToken = (
  prefix: "ci1" | "cg1" | "cp1",
  bytes: Uint8Array,
): PublicIdentityWrapper => {
  const owned = Uint8Array.from(bytes);
  return Object.freeze({ bytes: owned.buffer, key: tokenKey(prefix, owned) });
};

export const copyIdentityWrapperBytes = (value: PublicIdentityWrapper): Uint8Array =>
  Uint8Array.from(new Uint8Array(value.bytes));

export const positionTokenKey = (bytes: Uint8Array): string => tokenKey("cp1", bytes);

const GROUP_TOKEN_DOMAIN = new TextEncoder().encode("CCGI");
const GROUP_TOKEN_BYTES = 69;

export type GroupTokenValue = Readonly<{
  fieldLineageKeyHex: string;
  epoch: bigint;
  rawGroupIdHex: string;
}>;

export function encodeGroupTokenV1(value: GroupTokenValue): Uint8Array {
  return positionConcat([
    GROUP_TOKEN_DOMAIN,
    new Uint8Array([1]),
    changeFixedHex(value.fieldLineageKeyHex, 32, "group token lineage key"),
    positionU64(value.epoch),
    positionFixedHex(value.rawGroupIdHex, 24, "group token group id"),
  ]);
}

export function decodeGroupTokenV1(bytes: Uint8Array): GroupTokenValue {
  const owned = bytes.slice();
  if (owned.length !== GROUP_TOKEN_BYTES) throw new TypeError("group token has invalid width");
  if (!GROUP_TOKEN_DOMAIN.every((byte, index) => owned[index] === byte) || owned[4] !== 1)
    throw new TypeError("group token has unsupported version");
  const value: GroupTokenValue = {
    fieldLineageKeyHex: writerHex(owned.slice(5, 37)),
    epoch: positionView(owned.slice(37, 45)).getBigUint64(0),
    rawGroupIdHex: writerHex(owned.slice(45)),
  };
  positionFixedHex(value.rawGroupIdHex, 24, "group token group id");
  return value;
}

export const groupTokenKey = (bytes: Uint8Array): string => tokenKey("cg1", bytes);

export function validateGroupToken(
  value: GroupTokenValue,
  expected: Readonly<{ fieldLineageKeyHex: string; epoch: bigint }>,
  currentOrdinaryGroupIds: ReadonlySet<string>,
): void {
  if (value.fieldLineageKeyHex !== expected.fieldLineageKeyHex)
    throw new TypeError("scopeMismatch");
  if (value.epoch !== expected.epoch) throw new TypeError("staleEpoch");
  if (!currentOrdinaryGroupIds.has(value.rawGroupIdHex)) throw new TypeError("unknownGroup");
}

const IDENTITY_TOKEN_MAGIC = new TextEncoder().encode("CCII");
const IDENTITY_TOKEN_BYTES = 71;
const IDENTITY_TAG = {
  operation: 1,
  container: 2,
  element: 3,
  node: 4,
  position: 5,
} as const satisfies Readonly<Record<IdentityKind, number>>;

export type IdentityTokenValue = Readonly<{
  kind: IdentityKind;
  fieldLineageKeyHex: string;
  epoch: bigint;
  rawIdentityHex: string;
}>;

export function encodeIdentityTokenV1(value: IdentityTokenValue): Uint8Array {
  return positionConcat([
    IDENTITY_TOKEN_MAGIC,
    new Uint8Array([1, IDENTITY_TAG[value.kind]]),
    changeFixedHex(value.fieldLineageKeyHex, 32, "identity token lineage key"),
    positionU64(value.epoch),
    positionFixedHex(value.rawIdentityHex, 25, "identity token raw identity"),
  ]);
}

export function decodeIdentityTokenV1(bytes: Uint8Array): IdentityTokenValue {
  const owned = bytes.slice();
  if (owned.length !== IDENTITY_TOKEN_BYTES)
    throw new TypeError("identity token has invalid width");
  if (!IDENTITY_TOKEN_MAGIC.every((byte, index) => owned[index] === byte) || owned[4] !== 1)
    throw new TypeError("identity token has unsupported version");
  const kind = (Object.entries(IDENTITY_TAG) as readonly (readonly [IdentityKind, number])[]).find(
    ([, tag]) => tag === owned[5],
  )?.[0];
  if (kind === undefined) throw new TypeError("identity token has unknown kind");
  const rawIdentityHex = writerHex(owned.slice(46));
  positionFixedHex(rawIdentityHex, 25, "identity token raw identity");
  return {
    kind,
    fieldLineageKeyHex: writerHex(owned.slice(6, 38)),
    epoch: positionView(owned.slice(38, 46)).getBigUint64(0),
    rawIdentityHex,
  };
}

export const identityTokenKey = (bytes: Uint8Array): string => tokenKey("ci1", bytes);

export const scalarIdentityBytes = (
  operationToken: Uint8Array,
  scalarOffset: number,
): Uint8Array => {
  if (operationToken.length !== IDENTITY_TOKEN_BYTES)
    throw new TypeError("scalar operation token width");
  const decoded = decodeIdentityTokenV1(operationToken);
  if (decoded.kind !== "operation") throw new TypeError("scalar identity requires operation token");
  if (!Number.isInteger(scalarOffset) || scalarOffset < 0 || scalarOffset > 0xffff)
    throw new TypeError("scalar offset exceeds u16");
  return positionConcat([operationToken.slice(), positionU16(scalarOffset)]);
};

export const scalarIdentityKey = (operationToken: Uint8Array, scalarOffset: number): string =>
  tokenKey("cs1", scalarIdentityBytes(operationToken, scalarOffset));

export function validateIdentityToken(
  value: IdentityTokenValue,
  expected: Readonly<{ fieldLineageKeyHex: string; epoch: bigint; kind: IdentityKind }>,
  currentRawIdentityHexes: ReadonlySet<string>,
): void {
  if (value.fieldLineageKeyHex !== expected.fieldLineageKeyHex)
    throw new TypeError("scopeMismatch");
  if (value.epoch !== expected.epoch) throw new TypeError("staleEpoch");
  if (value.kind !== expected.kind) throw new TypeError("wrongIdentityKind");
  if (!currentRawIdentityHexes.has(value.rawIdentityHex)) throw new TypeError("unknownIdentity");
}

const LIST_ROUTE_DOMAIN = new TextEncoder().encode("convex-crdt/page-route/v1\0");
const compareRawBytes = (left: Uint8Array, right: Uint8Array): number =>
  Buffer.compare(Buffer.from(left), Buffer.from(right));
const listRoute = (family: 9 | 10, semanticKey: Uint8Array): Uint8Array =>
  changeHash([LIST_ROUTE_DOMAIN, new Uint8Array([family]), semanticKey]);
const listPages = (
  values: readonly string[],
  pageItems: number,
): readonly (readonly string[])[] => {
  const pages: string[][] = [];
  for (let at = 0; at < values.length; at += pageItems)
    pages.push(values.slice(at, at + pageItems));
  return pages;
};

export function deriveDeterministicListPages(
  fixture: ListOrderFixture,
  mutant?: "javascriptUtf16" | "insertionOrder",
): Readonly<{
  set: readonly (readonly string[])[];
  map: readonly (readonly string[])[];
  textMark: readonly (readonly string[])[];
}> {
  const container = changeFixedHex(fixture.containerIdHex, 25, "list-order container");
  const routed = (
    family: 9 | 10,
    entries: readonly Readonly<{ value: string; semanticKey: Uint8Array }>[],
  ): string[] => {
    if (mutant === "insertionOrder") return entries.map(({ value }) => value);
    if (mutant === "javascriptUtf16") return entries.map(({ value }) => value).sort();
    return entries
      .map((entry) => ({ ...entry, route: listRoute(family, entry.semanticKey) }))
      .sort(
        (left, right) =>
          compareRawBytes(left.route, right.route) ||
          compareRawBytes(left.semanticKey, right.semanticKey),
      )
      .map(({ value }) => value);
  };
  const set = routed(
    9,
    fixture.set.entries.map(({ name, valueDigestHex }) => ({
      value: name,
      semanticKey: positionConcat([
        container,
        changeFixedHex(valueDigestHex, 32, "set value digest"),
      ]),
    })),
  );
  const map = routed(
    10,
    fixture.map.keys.map((key) => {
      const keyBytes = new TextEncoder().encode(key);
      return {
        value: key,
        semanticKey: positionConcat([container, changeU32(keyBytes.length), keyBytes]),
      };
    }),
  );
  const textMark =
    mutant === "insertionOrder"
      ? [...fixture.textMark.keys]
      : mutant === "javascriptUtf16"
        ? [...fixture.textMark.keys].sort()
        : [...fixture.textMark.keys].sort((left, right) =>
            compareRawBytes(new TextEncoder().encode(left), new TextEncoder().encode(right)),
          );
  return {
    set: listPages(set, fixture.pageItems),
    map: listPages(map, fixture.pageItems),
    textMark: listPages(textMark, fixture.pageItems),
  };
}

export function validateListContinuationSelector(
  expected: string,
  received: string,
  mutant?: "cursorWithoutSelector",
): void {
  if (mutant !== "cursorWithoutSelector" && expected !== received)
    throw new TypeError("cursorSelectorMismatch");
}

export function wrapRestoredIdentity(
  input: Readonly<{
    fieldLineageKeyHex: string;
    epoch: bigint;
    rawIdentityHex: string;
    knownInRestoredState: boolean;
  }>,
): Readonly<{ fieldLineageKeyHex: string; epoch: bigint; rawIdentityHex: string }> {
  changeFixedHex(input.fieldLineageKeyHex, 32, "restored identity lineage key");
  if (!input.knownInRestoredState) throw new TypeError("unknown restored identity");
  return {
    fieldLineageKeyHex: input.fieldLineageKeyHex,
    epoch: input.epoch,
    rawIdentityHex: input.rawIdentityHex,
  };
}

export function useRestoredIdentity(
  value: Readonly<{ fieldLineageKeyHex: string; epoch: bigint; rawIdentityHex: string }>,
  input: Readonly<{
    kind: "sequence" | "text" | "tree" | "container";
    action: "move" | "retract" | "get";
    fieldLineageKeyHex: string;
    epoch: bigint;
    currentRawIdentityHexes: ReadonlySet<string>;
  }>,
): "accepted" {
  if (value.fieldLineageKeyHex !== input.fieldLineageKeyHex) throw new TypeError("scopeMismatch");
  if (value.epoch !== input.epoch) throw new TypeError("staleEpoch");
  if (!input.currentRawIdentityHexes.has(value.rawIdentityHex))
    throw new TypeError("unknown restored identity");
  const allowed =
    (input.kind === "sequence" && (input.action === "move" || input.action === "retract")) ||
    (input.kind === "text" && input.action === "retract") ||
    (input.kind === "tree" && (input.action === "move" || input.action === "retract")) ||
    (input.kind === "container" && input.action === "get");
  if (!allowed) throw new TypeError("restored identity used on wrong surface");
  return "accepted";
}

export function validatePositionAnchor(
  input: Readonly<{
    known: boolean;
    collected: boolean;
    scalarOffset?: number;
    scalarCount?: number;
    encodedParent?: string | null;
    historicalParent?: string | null;
  }>,
): void {
  if (!input.known) throw new TypeError("position anchor is unknown");
  if (input.collected) throw new TypeError("position anchor was collected");
  if (
    input.scalarOffset !== undefined &&
    (input.scalarCount === undefined || input.scalarOffset >= input.scalarCount)
  ) {
    throw new TypeError("position scalar is out of range");
  }
  if ((input.encodedParent ?? null) !== (input.historicalParent ?? null))
    throw new TypeError("position tree parent differs");
}

export function validateCaptureGap(length: number, position: number, affinity: unknown): void {
  if (!Number.isSafeInteger(position) || position < 0 || position > length)
    throw new TypeError("position capture index is invalid");
  if (affinity !== "left" && affinity !== "right")
    throw new TypeError("position capture affinity is invalid");
}

export function resolveSameTokenTwice(input: {
  affinity: "left" | "right";
  capturedLeft: string;
  firstInserted: string;
}): readonly string[] {
  return input.affinity === "left"
    ? [input.capturedLeft, input.capturedLeft]
    : [input.capturedLeft, input.firstInserted];
}

export function listViewportIndexes(
  input: Readonly<{
    visibleLength: bigint;
    startIndex: bigint;
    numItems: number;
  }>,
): Readonly<{ indexes: readonly bigint[]; continuation: bigint | null; prefixItemsRead: 0 }> {
  const maximum = (1n << 64n) - 1n;
  if (input.visibleLength < 0n || input.visibleLength > maximum)
    throw new TypeError("visible length is not u64");
  if (input.startIndex < 0n || input.startIndex > input.visibleLength)
    throw new TypeError("position index is outside the visible length");
  if (!Number.isSafeInteger(input.numItems) || input.numItems < 1 || input.numItems > 64)
    throw new TypeError("page size is invalid");
  const indexes: bigint[] = [];
  for (
    let index = input.startIndex;
    index < input.visibleLength && indexes.length < input.numItems;
    index += 1n
  ) {
    indexes.push(index);
  }
  const continuation =
    indexes.length === input.numItems && indexes.at(-1)! + 1n < input.visibleLength
      ? indexes.at(-1)! + 1n
      : null;
  return { indexes, continuation, prefixItemsRead: 0 };
}

export function buildEncodedReadPage(
  testCase: PageEncodingFixture["cases"][number],
  maximumBytes: number,
  mutant?: "itemCountOnly" | "postWriteOverfull",
): Readonly<{ items: number; bytes: number; continuation: boolean; overfullWrite: boolean }> {
  const values = Array.from({ length: testCase.itemCount }, (_, index) => {
    const length =
      index === testCase.itemCount - 1 && testCase.lastItemBytes !== undefined
        ? testCase.lastItemBytes
        : testCase.itemBytes;
    return new Uint8Array(length).fill(testCase.itemByte);
  });
  const committed: Uint8Array[] = [];
  let bytesWritten = 0;
  let overfullWrite = false;
  for (const value of values) {
    if (mutant === "itemCountOnly") {
      committed.push(value);
      bytesWritten += value.length;
      continue;
    }
    if (mutant === "postWriteOverfull") {
      committed.push(value);
      bytesWritten += value.length;
      if (bytesWritten > maximumBytes) {
        overfullWrite = true;
        break;
      }
      continue;
    }
    if (bytesWritten + value.length > maximumBytes) break;
    committed.push(value);
    bytesWritten += value.length;
  }
  return {
    items: committed.length,
    bytes: bytesWritten,
    continuation: committed.length < values.length,
    overfullWrite,
  };
}

export function splitTextReadPage(
  textValue: string,
  maximumScalars: number,
): Readonly<{ text: string; scalars: number; utf8Bytes: number; continuation: boolean }> {
  const scalars = Array.from(textValue);
  const selected = scalars.slice(0, maximumScalars);
  const text = selected.join("");
  return {
    text,
    scalars: selected.length,
    utf8Bytes: new TextEncoder().encode(text).length,
    continuation: selected.length < scalars.length,
  };
}

const CHANGE_LINEAGE_DOMAIN = new TextEncoder().encode("convex-crdt/change-lineage/v1\0");
const CHANGE_CURSOR_SEAL_DOMAIN = new TextEncoder().encode("convex-crdt/change-cursor-seal/v1\0");

export type ChangeCursorValue = Readonly<{
  phase: "baseline" | "steady";
  version: bigint;
  ordinal: number;
  materializedKeyHex: string;
}>;

function changeU32(value: number): Uint8Array {
  if (!Number.isSafeInteger(value) || value < 0 || value > 0xffff_ffff)
    throw new TypeError("change cursor integer is not u32");
  const output = new Uint8Array(4);
  new DataView(output.buffer).setUint32(0, value);
  return output;
}

function changeHash(parts: readonly Uint8Array[]): Uint8Array {
  const hash = createHash("sha256");
  for (const part of parts) hash.update(part);
  return new Uint8Array(hash.digest());
}

function changeCursorSeal(cursorKey: Uint8Array, payload: Uint8Array): Uint8Array {
  return new Uint8Array(
    createHmac("sha256", cursorKey).update(CHANGE_CURSOR_SEAL_DOMAIN).update(payload).digest(),
  );
}

function changeLineageHash(fieldLineage: string): Uint8Array {
  const lineage = new TextEncoder().encode(fieldLineage);
  return changeHash([CHANGE_LINEAGE_DOMAIN, changeU32(lineage.length), lineage]);
}

export function encodeChangeCursorV1(
  scope: Readonly<{ fieldLineage: string; replicaIdHex: string; cursorKeyHex: string }>,
  value: ChangeCursorValue,
): string {
  const lineage = new TextEncoder().encode(scope.fieldLineage);
  const replica = positionFixedHex(scope.replicaIdHex, 16, "change replica id");
  const cursorKey = changeFixedHex(scope.cursorKeyHex, 32, "change cursor key");
  const materializedKey = lowercaseHex(value.materializedKeyHex, "change materialized key");
  const keyBytes = Uint8Array.from(materializedKey.match(/../g) ?? [], (pair) =>
    Number.parseInt(pair, 16),
  );
  if (keyBytes.length > 64) throw new TypeError("change materialized key is too long");
  if (value.ordinal < 0 || value.ordinal > 0xffff || !Number.isInteger(value.ordinal))
    throw new TypeError("change cursor ordinal is not u16");
  const phase =
    value.phase === "baseline"
      ? positionConcat([
          new Uint8Array([0]),
          positionU64(value.version),
          keyBytes.length === 0
            ? new Uint8Array([0])
            : positionConcat([new Uint8Array([1, keyBytes.length]), keyBytes]),
        ])
      : positionConcat([
          new Uint8Array([1]),
          positionU64(value.version),
          positionU16(value.ordinal),
        ]);
  if (value.phase === "steady" && keyBytes.length !== 0)
    throw new TypeError("steady change cursor carries a materialized key");
  const payload = positionConcat([
    new TextEncoder().encode("CCCH"),
    new Uint8Array([1]),
    replica,
    changeU32(lineage.length),
    changeLineageHash(scope.fieldLineage),
    phase,
  ]);
  const seal = changeCursorSeal(cursorKey, payload);
  const encoded = Buffer.from(positionConcat([payload, seal])).toString("base64url");
  if (encoded.length > BINDING_MAX_CURSOR_BYTES) throw new TypeError("change cursor is too long");
  return encoded;
}

export function decodeChangeCursorV1(
  scope: Readonly<{ fieldLineage: string; replicaIdHex: string; cursorKeyHex: string }>,
  cursor: string,
): ChangeCursorValue {
  if (new TextEncoder().encode(cursor).length > BINDING_MAX_CURSOR_BYTES)
    throw new TypeError("change cursor is too long");
  if (!/^[A-Za-z0-9_-]+$/.test(cursor)) throw new TypeError("change cursor is not base64url");
  const bytes = new Uint8Array(Buffer.from(cursor, "base64url"));
  if (Buffer.from(bytes).toString("base64url") !== cursor)
    throw new TypeError("change cursor is not canonical base64url");
  if (bytes.length < 32) throw new TypeError("change cursor is truncated");
  const payload = bytes.slice(0, -32);
  const seal = bytes.slice(-32);
  const cursorKey = changeFixedHex(scope.cursorKeyHex, 32, "change cursor key");
  const expectedSeal = changeCursorSeal(cursorKey, payload);
  if (!timingSafeEqual(seal, expectedSeal)) throw new TypeError("change cursor seal is invalid");
  let offset = 0;
  const take = (length: number): Uint8Array => {
    if (length > payload.length - offset) throw new TypeError("change cursor is truncated");
    const result = payload.slice(offset, offset + length);
    offset += length;
    return result;
  };
  const byte = (): number => take(1)[0]!;
  if (new TextDecoder().decode(take(4)) !== "CCCH" || byte() !== 1)
    throw new TypeError("change cursor version is unsupported");
  const replica = take(16);
  const expectedReplica = positionFixedHex(scope.replicaIdHex, 16, "change replica id");
  if (!timingSafeEqual(replica, expectedReplica))
    throw new TypeError("change cursor replica differs");
  const lineageLength = positionView(take(4)).getUint32(0);
  const expectedLineage = new TextEncoder().encode(scope.fieldLineage);
  const lineageHash = take(32);
  if (
    lineageLength !== expectedLineage.length ||
    !timingSafeEqual(lineageHash, changeLineageHash(scope.fieldLineage))
  ) {
    throw new TypeError("change cursor lineage differs");
  }
  const phaseTag = byte();
  const version = positionView(take(8)).getBigUint64(0);
  let result: ChangeCursorValue;
  if (phaseTag === 0) {
    const keyTag = byte();
    const materializedKeyHex =
      keyTag === 0
        ? ""
        : keyTag === 1
          ? writerHex(take(byte()))
          : (() => {
              throw new TypeError("change baseline key tag is unknown");
            })();
    if (materializedKeyHex.length > 128) throw new TypeError("change materialized key is too long");
    result = { phase: "baseline", version, ordinal: 0, materializedKeyHex };
  } else if (phaseTag === 1) {
    const ordinal = positionView(take(2)).getUint16(0);
    result = { phase: "steady", version, ordinal, materializedKeyHex: "" };
  } else {
    throw new TypeError("change cursor phase is unknown");
  }
  if (offset !== payload.length) throw new TypeError("change cursor has trailing bytes");
  return result;
}

export type DerivedChange = Readonly<{
  version: bigint;
  isLast: boolean;
  origin: Readonly<Record<string, unknown>>;
  container: Readonly<{ kind: string; ref: string | null }>;
  owners: readonly Readonly<{ kind: string; ref: string | null }>[];
  type: string;
  payload: Readonly<Record<string, unknown>>;
}>;

export function deriveOwnerPath(
  depth: number,
  maximum = 64,
): readonly Readonly<{ kind: string; ref: string | null }>[] {
  if (!Number.isSafeInteger(depth) || depth < 0) throw new TypeError("owner depth is invalid");
  if (depth > maximum) throw new TypeError("limitExceeded");
  return [
    { kind: "map", ref: null },
    ...Array.from({ length: depth }, (_, index) => ({
      kind: "map",
      ref: `own:${index + 1}:0`,
    })),
  ];
}

function changeOrigin(action: ChangeAction): Readonly<Record<string, unknown>> {
  if (action.source === "restore") {
    return { type: "restore", previousEpoch: action.previousEpoch, epoch: action.epoch };
  }
  if (action.source === "recovery") {
    return { type: "recovery", groupId: action.groupId, action: "refusalRemove" };
  }
  return action.groupKind === "visibility"
    ? {
        type: action.source,
        groupId: action.groupId,
        groupKind: "visibility",
        targetGroupId: action.targetGroupId,
        visible: action.visible,
      }
    : { type: action.source, groupId: action.groupId, groupKind: "ordinary" };
}

export function deriveMaterializedChanges(action: ChangeAction, version: bigint): DerivedChange[] {
  if (!action.wins) return [];
  const group = action.groupId ?? "restore";
  const root = { kind: "map", ref: null } as const;
  const containerKinds: Record<ChangeAction["operation"], string> = {
    register: "register",
    count: "count",
    set: "set",
    map: "map",
    sequenceInsert: "sequence",
    sequenceMove: "sequence",
    sequenceRetract: "sequence",
    textAndMark: "text",
    textRetract: "text",
    markRetract: "text",
    treeInsert: "tree",
    treeMove: "tree",
    treeRetract: "tree",
    containerActivate: "text",
    containerDeactivate: "text",
    reset: "map",
  };
  const container = { kind: containerKinds[action.operation], ref: null };
  const common = { version, origin: changeOrigin(action), container, owners: [root] };
  const make = (type: string, payload: Record<string, unknown>): DerivedChange => ({
    ...common,
    type,
    payload,
    isLast: false,
  });
  const operationId = `${group}:0`;
  let items: DerivedChange[];
  switch (action.operation) {
    case "register":
      items = [
        make("register", {
          value:
            action.groupKind === "visibility" && action.visible === false
              ? null
              : { operationId, value: group },
        }),
      ];
      break;
    case "count":
      items = [make("count", { value: "1" })];
      break;
    case "set":
      items = [make("set", { value: group, present: true })];
      break;
    case "map":
      items = [make("map", { key: "title", value: { key: "title", operationId, value: group } })];
      break;
    case "sequenceInsert":
      items = [
        make("sequence", {
          left: null,
          right: null,
          removed: [],
          values: [{ id: operationId, positionId: operationId, value: group }],
        }),
      ];
      break;
    case "sequenceMove":
      items = [
        make("sequence", {
          left: null,
          right: null,
          removed: [],
          values: [{ id: "alice:3:0", positionId: operationId, value: "alice:3" }],
        }),
      ];
      break;
    case "sequenceRetract":
      items = [make("sequence", { left: null, right: null, removed: ["alice:3:0"], values: [] })];
      break;
    case "textAndMark":
      items = [
        make("text", {
          left: null,
          right: null,
          removed: [],
          values: [{ text: "🧪", scalarIds: [`${operationId}/0`] }],
        }),
        make("textMark", {
          key: "bold",
          scalarIds: [`${operationId}/0`],
          value: { key: "bold", operationId: `${group}:1`, value: true },
        }),
      ];
      break;
    case "textRetract":
      items = [make("text", { left: null, right: null, removed: ["bob:4:0/0"], values: [] })];
      break;
    case "markRetract":
      items = [make("textMark", { key: "bold", scalarIds: ["bob:4:0/0"], value: null })];
      break;
    case "treeInsert":
    case "treeMove":
    case "treeRetract": {
      const value =
        action.operation === "treeRetract"
          ? null
          : { id: "bob:5:0", parentNodeId: null, positionId: operationId, value: "node" };
      const previous =
        action.operation === "treeInsert"
          ? null
          : { id: "bob:5:0", parentNodeId: null, positionId: "bob:5:0", value: "node" };
      items = [make("tree", { nodeId: "bob:5:0", previous, value })];
      break;
    }
    case "containerActivate":
      items = [make("container", { state: "active" })];
      break;
    case "containerDeactivate":
      items = [make("container", { state: "dormant" })];
      break;
    case "reset":
      items = [make("reset", {})];
      break;
  }
  return items.map((item, index) => ({
    ...item,
    ...(action.operation === "containerActivate" || action.operation === "containerDeactivate"
      ? {
          container: { kind: "text", ref: operationId },
          owners: deriveOwnerPath(2),
        }
      : {}),
    isLast: index === items.length - 1,
  }));
}

// ChangeItem: the canonical change-item bytes registered in BINDING.md. The
// overflow and retention meters below are derived from these bytes and from
// nothing else; a caller-supplied count or a JSON/UTF-16 proxy length is the
// exact class of metric the codec bans.
const CHANGE_TYPE_TAGS = [
  "reset",
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "textMark",
  "tree",
  "container",
] as const;
const CHANGE_CONTAINER_KIND_TAGS = [
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
] as const;
const CHANGE_MAX_VALUE_BYTES = 196_608;
const CHANGE_MAX_VALUE_DEPTH = 16;
const CHANGE_MAX_OWNER_ENTRIES = 65;
const CHANGE_GROUP_ID = /^([^:]+):(0|[1-9][0-9]*)$/;
const CHANGE_OP_ID = /^([^:]+):(0|[1-9][0-9]*):(0|[1-9][0-9]*)$/;
const CHANGE_SCALAR_ID = /^([^:]+):(0|[1-9][0-9]*):(0|[1-9][0-9]*)\/(0|[1-9][0-9]*)$/;
const CHANGE_DECIMAL = /^(0|-?[1-9][0-9]*)$/;

export type ChangeActorTable = Readonly<Record<string, string>>;
export type ChangeItemContainer = Readonly<{
  kind: (typeof CHANGE_CONTAINER_KIND_TAGS)[number];
  ref: string | null;
}>;
export type ChangeItemOrigin =
  | Readonly<{ type: "authoring" | "import"; groupKind: "ordinary"; groupId: string }>
  | Readonly<{
      type: "authoring" | "import";
      groupKind: "visibility";
      groupId: string;
      targetGroupId: string;
      visible: boolean;
    }>
  | Readonly<{ type: "recovery"; groupId: string; action: "refusalRemove" }>
  | Readonly<{ type: "restore"; previousEpoch: string; epoch: string }>
  | Readonly<{ type: "baseline" }>;
export type ChangeRegisterEntry = Readonly<{ operationId: string; value: CanonicalValue }>;
export type ChangeMapEntry = Readonly<{
  key: string;
  operationId: string;
  value: CanonicalValue;
}>;
export type ChangeSequenceEntry = Readonly<{
  id: string;
  positionId: string;
  value: CanonicalValue;
}>;
export type ChangeTextRun = Readonly<{ text: string; scalarIds: readonly string[] }>;
export type ChangeTextMark = Readonly<{
  key: string;
  operationId: string;
  value: CanonicalValue;
}>;
export type ChangeTreeEntry = Readonly<{
  id: string;
  parentNodeId: string | null;
  positionId: string;
  value: CanonicalValue;
}>;
export type EncodableChangeItem = Readonly<{
  version: string;
  isLast: boolean;
  origin: ChangeItemOrigin;
  container: ChangeItemContainer;
  owners: readonly ChangeItemContainer[];
}> &
  (
    | Readonly<{ type: "reset" }>
    | Readonly<{ type: "register"; value: ChangeRegisterEntry | null }>
    | Readonly<{ type: "count"; value: string }>
    | Readonly<{ type: "set"; value: CanonicalValue; present: boolean }>
    | Readonly<{ type: "map"; key: string; value: ChangeMapEntry | null }>
    | Readonly<{
        type: "sequence";
        left: string | null;
        right: string | null;
        removed: readonly string[];
        values: readonly ChangeSequenceEntry[];
      }>
    | Readonly<{
        type: "text";
        left: string | null;
        right: string | null;
        removed: readonly string[];
        values: readonly ChangeTextRun[];
      }>
    | Readonly<{
        type: "textMark";
        key: string;
        scalarIds: readonly string[];
        value: ChangeTextMark | null;
      }>
    | Readonly<{
        type: "tree";
        nodeId: string;
        previous: ChangeTreeEntry | null;
        value: ChangeTreeEntry | null;
      }>
    | Readonly<{ type: "container"; state: "active" | "dormant" }>
  );

function changeU8(value: number): Uint8Array {
  if (!Number.isSafeInteger(value) || value < 0 || value > 0xff)
    throw new TypeError("change byte is out of range");
  return Uint8Array.of(value);
}

function changeVu32(value: number): Uint8Array {
  if (!Number.isSafeInteger(value) || value < 0 || value > 0xffff_ffff)
    throw new TypeError("change vu32 is out of range");
  const bytes: number[] = [];
  let rest = value;
  do {
    const low = rest & 0x7f;
    rest = Math.floor(rest / 128);
    bytes.push(rest === 0 ? low : low | 0x80);
  } while (rest !== 0);
  return Uint8Array.from(bytes);
}

function changeStringIsWellFormed(value: string): boolean {
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = value.charCodeAt(index + 1);
      if (Number.isNaN(next) || next < 0xdc00 || next > 0xdfff) return false;
      index += 1;
    } else if (code >= 0xdc00 && code <= 0xdfff) return false;
  }
  return true;
}

function changeString(value: string, path: string): Uint8Array {
  if (!changeStringIsWellFormed(value)) throw new TypeError(`${path} has an unpaired surrogate`);
  const utf8 = new TextEncoder().encode(value);
  return positionConcat([changeVu32(utf8.length), utf8]);
}

function changeDecimal(value: unknown, path: string): bigint {
  if (typeof value !== "string" || !CHANGE_DECIMAL.test(value))
    throw new TypeError(`${path} must be a canonical decimal string`);
  return BigInt(value);
}

function changeActorBytes(label: string, actors: ChangeActorTable, path: string): Uint8Array {
  const hex = actors[label];
  if (hex === undefined) throw new TypeError(`${path} names the unregistered actor ${label}`);
  if (!/^[0-9a-f]{32}$/.test(hex) || /^0+$/.test(hex))
    throw new TypeError(`${path} actor ${label} must be 16 nonzero lowercase hex bytes`);
  return Uint8Array.from(Buffer.from(hex, "hex"));
}

function changeGroupIdBytes(id: string, actors: ChangeActorTable, path: string): Uint8Array {
  const match = CHANGE_GROUP_ID.exec(id);
  if (!match) throw new TypeError(`${path} must be a readable group id`);
  return positionConcat([
    changeActorBytes(match[1]!, actors, path),
    positionU64(changeDecimal(match[2]!, `${path} counter`)),
  ]);
}

function changeOperationIdBytes(id: string, actors: ChangeActorTable, path: string): Uint8Array {
  const match = CHANGE_OP_ID.exec(id);
  if (!match) throw new TypeError(`${path} must be a readable operation id`);
  const ordinal = Number(match[3]!);
  if (ordinal > 0xff) throw new TypeError(`${path} ordinal exceeds u8`);
  return positionConcat([
    changeGroupIdBytes(`${match[1]!}:${match[2]!}`, actors, path),
    changeU8(ordinal),
  ]);
}

function changeScalarIdBytes(id: string, actors: ChangeActorTable, path: string): Uint8Array {
  const match = CHANGE_SCALAR_ID.exec(id);
  if (!match) throw new TypeError(`${path} must be a readable scalar id`);
  const offset = Number(match[4]!);
  if (offset > 32_767) throw new TypeError(`${path} scalar offset exceeds the v1 ceiling`);
  return positionConcat([
    changeOperationIdBytes(`${match[1]!}:${match[2]!}:${match[3]!}`, actors, path),
    positionU16(offset),
  ]);
}

function changeNullable(part: Uint8Array | null): Uint8Array {
  return part === null ? Uint8Array.of(0) : positionConcat([Uint8Array.of(1), part]);
}

function changeMagnitude(value: bigint): Uint8Array {
  let magnitude = value < 0n ? -value : value;
  const bytes: number[] = [];
  while (magnitude > 0n) {
    bytes.unshift(Number(magnitude & 0xffn));
    magnitude >>= 8n;
  }
  return Uint8Array.from(bytes);
}

function changeBigintValueBytes(decimal: string, path: string): Uint8Array {
  const value = changeDecimal(decimal, path);
  const magnitude = changeMagnitude(value);
  if (magnitude.length === 0) return Uint8Array.of(0);
  if (magnitude.length > 32) throw new TypeError(`${path} bigint magnitude exceeds 32 bytes`);
  return positionConcat([changeU8((value < 0n ? 0x80 : 0) | magnitude.length), magnitude]);
}

function changeExactCountBytes(decimal: string, path: string): Uint8Array {
  const value = changeDecimal(decimal, path);
  const magnitude = changeMagnitude(value);
  if (magnitude.length > 57) throw new TypeError(`${path} exact count magnitude exceeds 57 bytes`);
  return positionConcat([
    changeU8(value === 0n ? 0 : value > 0n ? 1 : 2),
    changeVu32(magnitude.length),
    magnitude,
  ]);
}

function changeFloatBits(bits: string, path: string): Uint8Array {
  if (!/^[0-9a-f]{16}$/.test(bits)) throw new TypeError(`${path} float bits must be 16 hex`);
  const bytes = Uint8Array.from(Buffer.from(bits, "hex"));
  const exponentAllOnes = (bytes[0]! & 0x7f) === 0x7f && (bytes[1]! & 0xf0) === 0xf0;
  const mantissaLow = (bytes[1]! & 0x0f) !== 0 || bytes.slice(2).some((byte) => byte !== 0);
  if (exponentAllOnes && mantissaLow && bits !== "7ff8000000000000")
    throw new TypeError(`${path} float uses a noncanonical NaN`);
  return bytes;
}

function changeValueTree(
  value: CanonicalValue,
  actors: ChangeActorTable,
  path: string,
  depth: number,
): Uint8Array {
  if (depth > CHANGE_MAX_VALUE_DEPTH) throw new TypeError(`${path} value nesting exceeds 16`);
  switch (value.type) {
    case "null":
      return Uint8Array.of(0);
    case "boolean":
      return Uint8Array.of(value.value ? 2 : 1);
    case "string":
      return positionConcat([Uint8Array.of(3), changeString(value.value, path)]);
    case "integer":
      return positionConcat([Uint8Array.of(4), changeBigintValueBytes(value.value, path)]);
    case "float":
      return positionConcat([Uint8Array.of(5), changeFloatBits(value.bits, path)]);
    case "bytes": {
      const bytes = Uint8Array.from(Buffer.from(value.base64, "base64"));
      if (Buffer.from(bytes).toString("base64") !== value.base64)
        throw new TypeError(`${path} bytes are not canonical base64`);
      return positionConcat([Uint8Array.of(6), changeVu32(bytes.length), bytes]);
    }
    case "container":
      if (!CHANGE_CONTAINER_KIND_TAGS.includes(value.kind))
        throw new TypeError(`${path} container value kind is unknown`);
      return positionConcat([
        Uint8Array.of(7),
        changeOperationIdBytes(value.containerId, actors, path),
      ]);
    case "array":
      return positionConcat([
        Uint8Array.of(8),
        changeVu32(value.items.length),
        ...value.items.map((item, index) =>
          changeValueTree(item, actors, `${path}[${index}]`, depth + 1),
        ),
      ]);
    case "object": {
      const encoder = new TextEncoder();
      const keys = value.entries.map(({ key }) => encoder.encode(key));
      for (let index = 1; index < keys.length; index += 1) {
        if (Buffer.compare(Buffer.from(keys[index - 1]!), Buffer.from(keys[index]!)) >= 0)
          throw new TypeError(`${path} object keys must be strictly increasing by UTF-8 bytes`);
      }
      return positionConcat([
        Uint8Array.of(9),
        changeVu32(value.entries.length),
        ...value.entries.map((entry, index) =>
          positionConcat([
            changeString(entry.key, `${path}.${entry.key}`),
            changeValueTree(entry.value, actors, `${path}[${index}]`, depth + 1),
          ]),
        ),
      ]);
    }
  }
}

function changeValue(value: CanonicalValue, actors: ChangeActorTable, path: string): Uint8Array {
  const encoded = changeValueTree(value, actors, path, 1);
  if (encoded.length > CHANGE_MAX_VALUE_BYTES)
    throw new TypeError(`${path} encoded value exceeds ${CHANGE_MAX_VALUE_BYTES} bytes`);
  return encoded;
}

function changeContainerEntry(
  entry: ChangeItemContainer,
  actors: ChangeActorTable,
  path: string,
): Uint8Array {
  const kindTag = CHANGE_CONTAINER_KIND_TAGS.indexOf(entry.kind);
  if (kindTag < 0) throw new TypeError(`${path} container kind is unknown`);
  const address =
    entry.ref === null
      ? Uint8Array.of(0)
      : positionConcat([Uint8Array.of(1), changeOperationIdBytes(entry.ref, actors, path)]);
  return positionConcat([address, changeU8(kindTag)]);
}

function changeOriginBytes(
  origin: ChangeItemOrigin,
  actors: ChangeActorTable,
  path: string,
): Uint8Array {
  if (origin.type === "baseline") return Uint8Array.of(6);
  if (origin.type === "restore") {
    return positionConcat([
      Uint8Array.of(5),
      positionU64(changeDecimal(origin.previousEpoch, `${path}.previousEpoch`)),
      positionU64(changeDecimal(origin.epoch, `${path}.epoch`)),
    ]);
  }
  if (origin.type === "recovery") {
    if (origin.action !== "refusalRemove") throw new TypeError(`${path}.action is unknown`);
    return positionConcat([
      Uint8Array.of(4),
      changeGroupIdBytes(origin.groupId, actors, `${path}.groupId`),
    ]);
  }
  const base = origin.type === "authoring" ? 0 : 2;
  if (origin.groupKind === "ordinary") {
    return positionConcat([
      changeU8(base),
      changeGroupIdBytes(origin.groupId, actors, `${path}.groupId`),
    ]);
  }
  return positionConcat([
    changeU8(base + 1),
    changeGroupIdBytes(origin.groupId, actors, `${path}.groupId`),
    changeGroupIdBytes(origin.targetGroupId, actors, `${path}.targetGroupId`),
    changeU8(origin.visible ? 1 : 0),
  ]);
}

function changeRegisterEntryBytes(
  entry: ChangeRegisterEntry,
  actors: ChangeActorTable,
  path: string,
): Uint8Array {
  return positionConcat([
    changeOperationIdBytes(entry.operationId, actors, `${path}.operationId`),
    changeValue(entry.value, actors, `${path}.value`),
  ]);
}

function changeKeyedEntryBytes(
  entry: ChangeMapEntry | ChangeTextMark,
  actors: ChangeActorTable,
  path: string,
): Uint8Array {
  return positionConcat([
    changeString(entry.key, `${path}.key`),
    changeOperationIdBytes(entry.operationId, actors, `${path}.operationId`),
    changeValue(entry.value, actors, `${path}.value`),
  ]);
}

function changeTreeEntryBytes(
  entry: ChangeTreeEntry,
  actors: ChangeActorTable,
  path: string,
): Uint8Array {
  return positionConcat([
    changeOperationIdBytes(entry.id, actors, `${path}.id`),
    changeNullable(
      entry.parentNodeId === null
        ? null
        : changeOperationIdBytes(entry.parentNodeId, actors, `${path}.parentNodeId`),
    ),
    changeOperationIdBytes(entry.positionId, actors, `${path}.positionId`),
    changeValue(entry.value, actors, `${path}.value`),
  ]);
}

function changeIdList(
  ids: readonly string[],
  actors: ChangeActorTable,
  path: string,
  bytes: (id: string, actors: ChangeActorTable, path: string) => Uint8Array,
): Uint8Array {
  return positionConcat([
    changeVu32(ids.length),
    ...ids.map((id, index) => bytes(id, actors, `${path}[${index}]`)),
  ]);
}

export function encodeChangeItem(item: EncodableChangeItem, actors: ChangeActorTable): Uint8Array {
  const path = `change.${item.type}`;
  const typeTag = CHANGE_TYPE_TAGS.indexOf(item.type);
  if (typeTag < 0) throw new TypeError(`${path} is an unknown change type`);
  if (item.owners.length > CHANGE_MAX_OWNER_ENTRIES)
    throw new TypeError(`${path}.owners exceeds the owner-path bound`);
  const parts: Uint8Array[] = [
    changeU8(typeTag),
    positionU64(changeDecimal(item.version, `${path}.version`)),
    changeU8(item.isLast ? 1 : 0),
    changeOriginBytes(item.origin, actors, `${path}.origin`),
    changeContainerEntry(item.container, actors, `${path}.container`),
    changeU8(item.owners.length),
    ...item.owners.map((owner, index) =>
      changeContainerEntry(owner, actors, `${path}.owners[${index}]`),
    ),
  ];
  switch (item.type) {
    case "reset":
      break;
    case "register":
      parts.push(
        changeNullable(
          item.value === null
            ? null
            : changeRegisterEntryBytes(item.value, actors, `${path}.value`),
        ),
      );
      break;
    case "count":
      parts.push(changeExactCountBytes(item.value, `${path}.value`));
      break;
    case "set":
      parts.push(changeValue(item.value, actors, `${path}.value`), changeU8(item.present ? 1 : 0));
      break;
    case "map":
      parts.push(
        changeString(item.key, `${path}.key`),
        changeNullable(
          item.value === null ? null : changeKeyedEntryBytes(item.value, actors, `${path}.value`),
        ),
      );
      break;
    case "sequence":
      parts.push(
        changeNullable(
          item.left === null ? null : changeOperationIdBytes(item.left, actors, `${path}.left`),
        ),
        changeNullable(
          item.right === null ? null : changeOperationIdBytes(item.right, actors, `${path}.right`),
        ),
        changeIdList(item.removed, actors, `${path}.removed`, changeOperationIdBytes),
        changeVu32(item.values.length),
        ...item.values.map((entry, index) =>
          positionConcat([
            changeOperationIdBytes(entry.id, actors, `${path}.values[${index}].id`),
            changeOperationIdBytes(entry.positionId, actors, `${path}.values[${index}].positionId`),
            changeValue(entry.value, actors, `${path}.values[${index}].value`),
          ]),
        ),
      );
      break;
    case "text":
      parts.push(
        changeNullable(
          item.left === null ? null : changeScalarIdBytes(item.left, actors, `${path}.left`),
        ),
        changeNullable(
          item.right === null ? null : changeScalarIdBytes(item.right, actors, `${path}.right`),
        ),
        changeIdList(item.removed, actors, `${path}.removed`, changeScalarIdBytes),
        changeVu32(item.values.length),
        ...item.values.map((run, index) => {
          const runPath = `${path}.values[${index}]`;
          if (run.text.length === 0) throw new TypeError(`${runPath}.text must be nonempty`);
          if ([...run.text].length !== run.scalarIds.length)
            throw new TypeError(`${runPath} scalarIds must carry one id per Unicode scalar`);
          return positionConcat([
            changeString(run.text, `${runPath}.text`),
            changeIdList(run.scalarIds, actors, `${runPath}.scalarIds`, changeScalarIdBytes),
          ]);
        }),
      );
      break;
    case "textMark":
      parts.push(
        changeString(item.key, `${path}.key`),
        changeIdList(item.scalarIds, actors, `${path}.scalarIds`, changeScalarIdBytes),
        changeNullable(
          item.value === null ? null : changeKeyedEntryBytes(item.value, actors, `${path}.value`),
        ),
      );
      break;
    case "tree":
      parts.push(
        changeOperationIdBytes(item.nodeId, actors, `${path}.nodeId`),
        changeNullable(
          item.previous === null
            ? null
            : changeTreeEntryBytes(item.previous, actors, `${path}.previous`),
        ),
        changeNullable(
          item.value === null ? null : changeTreeEntryBytes(item.value, actors, `${path}.value`),
        ),
      );
      break;
    case "container":
      parts.push(changeU8(item.state === "active" ? 0 : 1));
      break;
  }
  return positionConcat(parts);
}

function plainChangeValue(input: unknown, path: string): CanonicalValue {
  if (input === null) return { type: "null" };
  if (typeof input === "boolean") return { type: "boolean", value: input };
  if (typeof input === "string") return { type: "string", value: input };
  if (typeof input === "bigint") return { type: "integer", value: input.toString() };
  if (typeof input === "number") {
    const bytes = new Uint8Array(8);
    new DataView(bytes.buffer).setFloat64(0, Number.isNaN(input) ? Number.NaN : input);
    const bits = Number.isNaN(input) ? "7ff8000000000000" : Buffer.from(bytes).toString("hex");
    return { type: "float", bits };
  }
  if (Array.isArray(input)) {
    return {
      type: "array",
      items: input.map((item, index) => plainChangeValue(item, `${path}[${index}]`)),
    };
  }
  if (typeof input === "object") {
    const entries = Object.entries(input as Record<string, unknown>)
      .sort(([left], [right]) =>
        Buffer.compare(Buffer.from(left, "utf8"), Buffer.from(right, "utf8")),
      )
      .map(([key, value]) => ({ key, value: plainChangeValue(value, `${path}.${key}`) }));
    return { type: "object", entries };
  }
  throw new TypeError(`${path} is not a constructible change value`);
}

function derivedEntry(input: unknown, path: string): Record<string, unknown> {
  if (input === null || typeof input !== "object" || Array.isArray(input))
    throw new TypeError(`${path} must be an object`);
  return input as Record<string, unknown>;
}

function derivedText(input: unknown, path: string): string {
  if (typeof input !== "string") throw new TypeError(`${path} must be a string`);
  return input;
}

function derivedNullableEntry<Output>(
  input: unknown,
  path: string,
  map: (entry: Record<string, unknown>, path: string) => Output,
): Output | null {
  return input === null || input === undefined ? null : map(derivedEntry(input, path), path);
}

function derivedIdList(input: unknown, path: string): string[] {
  if (!Array.isArray(input)) throw new TypeError(`${path} must be a list`);
  return input.map((id, index) => derivedText(id, `${path}[${index}]`));
}

export function changeItemFromDerived(change: DerivedChange): EncodableChangeItem {
  const path = `derived.${change.type}`;
  const base = {
    version: change.version.toString(),
    isLast: change.isLast,
    origin: change.origin as ChangeItemOrigin,
    container: change.container as ChangeItemContainer,
    owners: change.owners as readonly ChangeItemContainer[],
  };
  const payload = change.payload;
  const keyed = (input: unknown, entryPath: string): ChangeMapEntry => {
    const entry = derivedEntry(input, entryPath);
    return {
      key: derivedText(entry.key, `${entryPath}.key`),
      operationId: derivedText(entry.operationId, `${entryPath}.operationId`),
      value: plainChangeValue(entry.value, `${entryPath}.value`),
    };
  };
  switch (change.type) {
    case "reset":
      return { ...base, type: "reset" };
    case "register":
      return {
        ...base,
        type: "register",
        value: derivedNullableEntry(payload.value, `${path}.value`, (entry, entryPath) => ({
          operationId: derivedText(entry.operationId, `${entryPath}.operationId`),
          value: plainChangeValue(entry.value, `${entryPath}.value`),
        })),
      };
    case "count":
      return { ...base, type: "count", value: derivedText(payload.value, `${path}.value`) };
    case "set":
      return {
        ...base,
        type: "set",
        value: plainChangeValue(payload.value, `${path}.value`),
        present: payload.present === true,
      };
    case "map":
      return {
        ...base,
        type: "map",
        key: derivedText(payload.key, `${path}.key`),
        value:
          payload.value === null || payload.value === undefined
            ? null
            : keyed(payload.value, `${path}.value`),
      };
    case "sequence":
      return {
        ...base,
        type: "sequence",
        left: payload.left === null ? null : derivedText(payload.left, `${path}.left`),
        right: payload.right === null ? null : derivedText(payload.right, `${path}.right`),
        removed: derivedIdList(payload.removed, `${path}.removed`),
        values: (Array.isArray(payload.values) ? payload.values : []).map((input, index) => {
          const entryPath = `${path}.values[${index}]`;
          const entry = derivedEntry(input, entryPath);
          return {
            id: derivedText(entry.id, `${entryPath}.id`),
            positionId: derivedText(entry.positionId, `${entryPath}.positionId`),
            value: plainChangeValue(entry.value, `${entryPath}.value`),
          };
        }),
      };
    case "text":
      return {
        ...base,
        type: "text",
        left: payload.left === null ? null : derivedText(payload.left, `${path}.left`),
        right: payload.right === null ? null : derivedText(payload.right, `${path}.right`),
        removed: derivedIdList(payload.removed, `${path}.removed`),
        values: (Array.isArray(payload.values) ? payload.values : []).map((input, index) => {
          const entryPath = `${path}.values[${index}]`;
          const entry = derivedEntry(input, entryPath);
          return {
            text: derivedText(entry.text, `${entryPath}.text`),
            scalarIds: derivedIdList(entry.scalarIds, `${entryPath}.scalarIds`),
          };
        }),
      };
    case "textMark":
      return {
        ...base,
        type: "textMark",
        key: derivedText(payload.key, `${path}.key`),
        scalarIds: derivedIdList(payload.scalarIds, `${path}.scalarIds`),
        value:
          payload.value === null || payload.value === undefined
            ? null
            : keyed(payload.value, `${path}.value`),
      };
    case "tree": {
      const treeEntry = (input: unknown, entryPath: string): ChangeTreeEntry | null =>
        derivedNullableEntry(input, entryPath, (entry) => ({
          id: derivedText(entry.id, `${entryPath}.id`),
          parentNodeId:
            entry.parentNodeId === null
              ? null
              : derivedText(entry.parentNodeId, `${entryPath}.parentNodeId`),
          positionId: derivedText(entry.positionId, `${entryPath}.positionId`),
          value: plainChangeValue(entry.value, `${entryPath}.value`),
        }));
      return {
        ...base,
        type: "tree",
        nodeId: derivedText(payload.nodeId, `${path}.nodeId`),
        previous: treeEntry(payload.previous, `${path}.previous`),
        value: treeEntry(payload.value, `${path}.value`),
      };
    }
    case "container":
      return {
        ...base,
        type: "container",
        state: payload.state === "active" ? "active" : "dormant",
      };
    default:
      throw new TypeError(`${path} is an unknown change type`);
  }
}

export function measureChangeVersion(
  items: readonly EncodableChangeItem[],
  actors: ChangeActorTable,
): number {
  return items.reduce((total, item) => total + encodeChangeItem(item, actors).length, 0);
}

export function changeOverflowDisposition(
  items: readonly EncodableChangeItem[],
  actors: ChangeActorTable,
  limits: ChangeFixture["limits"],
): "items" | "reset" {
  const bytes = measureChangeVersion(items, actors);
  return items.length > limits.versionItems || bytes > limits.versionBytes ? "reset" : "items";
}

export function changeRetentionFloor(input: {
  versions: readonly (readonly EncodableChangeItem[])[];
  actors: ChangeActorTable;
  limits: ChangeFixture["limits"];
}): bigint {
  const bytes = input.versions.reduce(
    (total, version) => total + measureChangeVersion(version, input.actors),
    0,
  );
  if (input.versions.length <= 1) return 1n;
  if (input.versions.length > input.limits.retainedVersions || bytes > input.limits.retainedBytes)
    return 2n;
  return 1n;
}

export function smallChangeItem(pad = 0): EncodableChangeItem {
  return {
    type: "set",
    version: "7",
    isLast: true,
    origin: { type: "authoring", groupKind: "ordinary", groupId: "alice:1" },
    container: { kind: "set", ref: null },
    owners: [],
    value: { type: "string", value: "x".repeat(pad) },
    present: true,
  };
}

export function changeItemsTotaling(
  target: number,
  actors: ChangeActorTable,
): EncodableChangeItem[] {
  const measure = (pad: number): number => encodeChangeItem(smallChangeItem(pad), actors).length;
  const overhead = measure(20_000) - 20_000;
  const items: EncodableChangeItem[] = [];
  let remaining = target;
  while (remaining > 190_000 + overhead) {
    items.push(smallChangeItem(150_000));
    remaining -= measure(150_000);
  }
  let pad = remaining - overhead;
  if (pad < 16_384) {
    pad = remaining - measure(0);
    for (let probe = Math.max(0, pad - 2); probe <= pad + 2; probe += 1) {
      if (measure(probe) === remaining) {
        pad = probe;
        break;
      }
    }
  }
  items.push(smallChangeItem(pad));
  if (measureChangeVersion(items, actors) !== target)
    throw new TypeError(`change items cannot reach exactly ${target} bytes`);
  return items;
}

export class TestChangeJournal {
  #version = 0n;
  #listeners = new Set<() => void>();
  #pending = false;
  readonly versions: DerivedChange[][] = [];

  subscribe(listener: () => void): () => void {
    this.#listeners.add(listener);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      this.#listeners.delete(listener);
    };
  }

  author(action: ChangeAction): string | undefined {
    this.#version += 1n;
    const items = deriveMaterializedChanges(action, this.#version);
    if (items.length > 0) this.versions.push(items);
    this.#pending ||= items.length > 0;
    return action.groupId;
  }

  deliverCallbacks(): void {
    if (!this.#pending) return;
    this.#pending = false;
    for (const listener of this.#listeners) {
      try {
        listener();
      } catch {
        // Listener isolation is part of the binding law.
      }
    }
  }
}

type MvccRecord = Readonly<{
  key: string;
  birthVersion: bigint;
  version: bigint;
  value: string | null;
}>;

export type MvccChange = Readonly<{
  type: "reset" | "value";
  version: bigint;
  origin: "baseline" | "steady";
  key: string;
  value: string | null;
}>;

export class TestChangeMvcc {
  #version: bigint;
  #floor = 1n;
  readonly #scope: Readonly<{ fieldLineage: string; replicaIdHex: string; cursorKeyHex: string }>;
  readonly #history = new Map<string, MvccRecord[]>();
  readonly #journal: MvccRecord[] = [];

  constructor(change: ChangeFixture) {
    this.#scope = {
      fieldLineage: change.fieldLineage,
      replicaIdHex: change.replicaId,
      cursorKeyHex: change.cursorKey,
    };
    this.#version = BigInt(change.baseline.highWater);
    for (let index = 0; index < change.baseline.stableKeys; index += 1) {
      const key = index.toString(16).padStart(4, "0");
      this.#history.set(key, [
        { key, birthVersion: 1n, version: this.#version, value: `base:${index}` },
      ]);
    }
  }

  write(key: string, value: string | null): bigint {
    lowercaseHex(key, "mvcc key");
    this.#version += 1n;
    const prior = this.#history.get(key) ?? [];
    const record = {
      key,
      birthVersion: prior[0]?.birthVersion ?? this.#version,
      version: this.#version,
      value,
    };
    prior.push(record);
    this.#history.set(key, prior);
    this.#journal.push(record);
    return this.#version;
  }

  trim(floor: bigint): void {
    if (floor <= this.#floor) return;
    this.#floor = floor;
    for (const [key, versions] of this.#history) {
      const prior = versions.filter(({ version }) => version <= floor).at(-1);
      const later = versions.filter(({ version }) => version > floor);
      this.#history.set(key, prior === undefined ? later : [prior, ...later]);
    }
    while (this.#journal[0] !== undefined && this.#journal[0].version < floor) {
      this.#journal.shift();
    }
  }

  direct(): Readonly<Record<string, string>> {
    return Object.fromEntries(
      [...this.#history.entries()].flatMap(([key, versions]) => {
        const value = versions.at(-1)?.value;
        return value === null || value === undefined ? [] : [[key, value]];
      }),
    );
  }

  list(cursor: string | null, numItems: number): TestPage<MvccChange> {
    if (!Number.isSafeInteger(numItems) || numItems < 1 || numItems > BINDING_MAX_PAGE_ITEMS)
      throw new TypeError("change numItems is invalid");
    let decoded: ChangeCursorValue =
      cursor === null
        ? { phase: "baseline", version: this.#version, ordinal: 0, materializedKeyHex: "" }
        : decodeChangeCursorV1(this.#scope, cursor);
    if (decoded.version < this.#floor) {
      decoded = { phase: "baseline", version: this.#version, ordinal: 0, materializedKeyHex: "" };
    }
    if (decoded.phase === "baseline") {
      const reset: MvccChange[] =
        decoded.materializedKeyHex === ""
          ? [{ type: "reset", version: decoded.version, origin: "baseline", key: "", value: null }]
          : [];
      const capacity = numItems - reset.length;
      const keys = [...this.#history.entries()]
        .filter(
          ([key, versions]) =>
            key > decoded.materializedKeyHex &&
            versions[0] !== undefined &&
            versions[0].birthVersion <= decoded.version,
        )
        .sort(([left], [right]) => left.localeCompare(right));
      const selected = keys.slice(0, capacity);
      const values: MvccChange[] = selected.flatMap(([key, versions]) => {
        const record = versions.filter(({ version }) => version <= decoded.version).at(-1);
        return record === undefined
          ? []
          : [
              {
                type: "value" as const,
                version: decoded.version,
                origin: "baseline" as const,
                key,
                value: record.value,
              },
            ];
      });
      const hasMore = keys.length > selected.length;
      const continueCursor = encodeChangeCursorV1(
        this.#scope,
        hasMore
          ? {
              phase: "baseline",
              version: decoded.version,
              ordinal: 0,
              materializedKeyHex: selected.at(-1)![0],
            }
          : {
              phase: "steady",
              version: decoded.version,
              ordinal: 0,
              materializedKeyHex: "",
            },
      );
      return { page: [...reset, ...values], isDone: false, continueCursor };
    }
    const candidates = this.#journal.filter(({ version }) => version > decoded.version);
    const selected = candidates.slice(0, numItems);
    const last = selected.at(-1);
    const continueCursor = encodeChangeCursorV1(this.#scope, {
      phase: "steady",
      version: last?.version ?? decoded.version,
      ordinal: 0,
      materializedKeyHex: "",
    });
    return {
      page: selected.map(({ key, value, version }) => ({
        type: "value",
        version,
        origin: "steady",
        key,
        value,
      })),
      isDone: candidates.length <= selected.length,
      continueCursor,
    };
  }
}

export function consumeMvccChanges(
  cache: Map<string, string>,
  changes: readonly MvccChange[],
): void {
  for (const change of changes) {
    if (change.type === "reset") {
      cache.clear();
    } else if (change.value === null) {
      cache.delete(change.key);
    } else {
      cache.set(change.key, change.value);
    }
  }
}

type Located = Readonly<{
  group: Group;
  operation: Operation;
  priority: readonly [bigint, string, bigint, bigint];
  visible: boolean;
}>;
type SequencePlacement = Located & {
  operation: Extract<Operation, { type: "sequenceInsert" | "sequenceMove" }>;
};
type TreePlacement = Located & {
  operation: Extract<Operation, { type: "treeInsert" | "treeMove" }>;
};
type Scalar = Readonly<{
  id: string;
  value: string;
  after: string | null;
  priority: Located["priority"];
  authoredVisible: boolean;
}>;

export type TestContainerRef = Readonly<{
  field: string;
  epoch: string;
  id: string;
  kind: string;
}>;

type Cursor = Readonly<{ readKey: string; generation: number; offset: number }>;
export type TestPage<T> = Readonly<{
  page: readonly T[];
  isDone: boolean;
  continueCursor: string;
}>;

const encoder = new TextEncoder();
let nextHandle = 1;
let nextRecoveryHandle = 1;

function compareBytes(left: string, right: string): number {
  const a = encoder.encode(left);
  const b = encoder.encode(right);
  for (let index = 0; index < Math.min(a.length, b.length); index += 1) {
    const difference = a[index]! - b[index]!;
    if (difference !== 0) return difference;
  }
  return a.length - b.length;
}

function comparePriority(left: Located["priority"], right: Located["priority"]): number {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  return (
    compareBytes(left[1], right[1]) ||
    (left[2] < right[2] ? -1 : left[2] > right[2] ? 1 : 0) ||
    (left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0)
  );
}

function heights(groups: readonly Group[]): Map<string, bigint> {
  const byId = new Map(groups.map((group) => [group.id, group]));
  const result = new Map<string, bigint>();
  const visit = (id: string): bigint => {
    const known = result.get(id);
    if (known !== undefined) return known;
    const group = byId.get(id);
    if (group === undefined) throw new TypeError(`unknown dependency ${id}`);
    const height = group.dependencyGroupIds.reduce((maximum, dependency) => {
      const candidate = visit(dependency) + 1n;
      return candidate > maximum ? candidate : maximum;
    }, 0n);
    result.set(id, height);
    return height;
  };
  for (const group of groups) visit(group.id);
  return result;
}

function locatedOperations(scenario: Scenario, delivery: readonly string[]): Located[] {
  const delivered = new Set(delivery);
  const groups = scenario.groups.filter(({ id }) => delivered.has(id));
  const groupHeights = heights(groups);
  const controls = new Map<string, Located>();
  for (const group of groups) {
    for (const operation of group.operations) {
      if (operation.type !== "groupVisibilityAssign") continue;
      const item: Located = {
        group,
        operation,
        priority: [
          groupHeights.get(group.id) ?? 0n,
          group.actorId,
          BigInt(group.counter),
          BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1)),
        ],
        visible: true,
      };
      const prior = controls.get(operation.groupId);
      if (prior === undefined || comparePriority(prior.priority, item.priority) < 0) {
        controls.set(operation.groupId, item);
      }
    }
  }
  return groups.flatMap((group) => {
    if (group.operations.every(({ type }) => type === "groupVisibilityAssign")) return [];
    const control = controls.get(group.id);
    const visible = !(
      control?.operation.type === "groupVisibilityAssign" && !control.operation.visible
    );
    return group.operations.flatMap((operation) =>
      operation.type === "groupVisibilityAssign"
        ? []
        : [
            {
              group,
              operation,
              priority: [
                groupHeights.get(group.id) ?? 0n,
                group.actorId,
                BigInt(group.counter),
                BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1)),
              ] as const,
              visible,
            },
          ],
    );
  });
}

function orderedPlacements<T extends SequencePlacement | TreePlacement>(
  placements: readonly T[],
  parentNodeId?: string | null,
): T[] {
  const byAnchor = new Map<string | null, T[]>();
  for (const placement of placements) {
    if (
      parentNodeId !== undefined &&
      "parentNodeId" in placement.operation &&
      placement.operation.parentNodeId !== parentNodeId
    ) {
      continue;
    }
    const bucket = byAnchor.get(placement.operation.afterPositionId) ?? [];
    bucket.push(placement);
    byAnchor.set(placement.operation.afterPositionId, bucket);
  }
  for (const bucket of byAnchor.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }
  const ordered: T[] = [];
  const visiting = new Set<string>();
  const visit = (anchor: string | null): void => {
    for (const item of byAnchor.get(anchor) ?? []) {
      if (visiting.has(item.operation.id)) continue;
      visiting.add(item.operation.id);
      ordered.push(item);
      visit(item.operation.id);
      visiting.delete(item.operation.id);
    }
  };
  visit(null);
  return ordered;
}

export class TestBindingReadSubject {
  readonly #handleId = nextHandle++;
  readonly #operations: Located[];
  readonly #materialized: Record<string, unknown>;
  readonly #delivery: readonly string[];
  readonly #cursors = new Map<string, Cursor>();
  #cursorCounter = 0;
  #generation = 0;
  #closed = false;

  constructor(
    readonly field: string,
    readonly epoch: string,
    readonly scenario: Scenario,
    readonly containerId: string,
    delivery?: readonly string[],
  ) {
    if (scenario.epoch !== epoch) throw new TypeError("scenario epoch mismatch");
    if (scenario.containers.length !== 1 || scenario.containers[0]?.id !== containerId) {
      throw new TypeError("binding source must name its one root container");
    }
    this.#delivery = [...(delivery ?? scenario.deliveries[0] ?? [])];
    this.#operations = locatedOperations(scenario, this.#delivery);
    const prefix = scenario.prefixes.find(
      (candidate) =>
        candidate.delivery.length === this.#delivery.length &&
        candidate.delivery.every((id, index) => id === this.#delivery[index]),
    );
    this.#materialized = (prefix?.expected ?? scenario.expected) as Record<string, unknown>;
  }

  reopen(): TestBindingReadSubject {
    this.#requireOpen();
    return new TestBindingReadSubject(
      this.field,
      this.epoch,
      this.scenario,
      this.containerId,
      this.#delivery,
    );
  }

  invalidate(): void {
    this.#requireOpen();
    this.#generation += 1;
  }

  close(): void {
    this.#closed = true;
  }

  registerGet(): RegisterEntry | null {
    this.#requireKind("register");
    const state = this.#state("register");
    if (state.assigned !== true) return null;
    const winner = this.#winner(
      this.#operations.filter(
        ({ operation, visible }) => visible && operation.type === "registerAssign",
      ),
    );
    if (winner?.operation.type !== "registerAssign") throw new TypeError("register winner absent");
    return { operationId: winner.operation.id, value: structuredClone(winner.operation.value) };
  }

  countGet(): bigint {
    this.#requireKind("count");
    return BigInt(text(this.#state("count").value, "materialized count.value"));
  }

  setHas(value: CanonicalValue): boolean {
    this.#requireKind("set");
    const needle = JSON.stringify(value);
    return this.#setValues().some((candidate) => JSON.stringify(candidate) === needle);
  }

  setPage(args: { numItems: number; cursor: string | null }): TestPage<CanonicalValue> {
    this.#requireKind("set");
    return this.#page("set.list", this.#setValues(), args);
  }

  mapGet(key: string): MapEntry | null {
    this.#requireKind("map");
    return this.#mapEntries().find((entry) => entry.key === key) ?? null;
  }

  mapPage(args: { numItems: number; cursor: string | null }): TestPage<MapEntry> {
    this.#requireKind("map");
    return this.#page("map.list", this.#mapEntries(), args);
  }

  sequenceGet(id: string): SequenceEntry | null {
    this.#requireKind("sequence");
    return this.#sequenceVisible().find((entry) => entry.id === id) ?? null;
  }

  sequencePage(args: { numItems: number; cursor: string | null }): TestPage<SequenceEntry> {
    this.#requireKind("sequence");
    return this.#page("sequence.list", this.#sequenceVisible(), args);
  }

  textGet(id: string): TextScalar | null {
    this.#requireKind("text");
    const scalar = this.#textScalars().find(
      (candidate) => candidate.id === id && candidate.visible,
    );
    return scalar === undefined ? null : { id: scalar.id, value: scalar.value };
  }

  textPage(args: { numItems: number; cursor: string | null }): TestPage<TextRun> {
    this.#requireKind("text");
    const visible = this.#textScalars().filter(({ visible }) => visible);
    const { offset, take, isDone, continueCursor } = this.#slice("text.list", visible.length, args);
    const scalars = visible.slice(offset, offset + take);
    return {
      page:
        scalars.length === 0
          ? []
          : [
              {
                text: scalars.map(({ value }) => value).join(""),
                scalarIds: scalars.map(({ id }) => id),
              },
            ],
      isDone,
      continueCursor,
    };
  }

  textMarkGet(scalarId: string, key: string): TextMark | null {
    this.#requireKind("text");
    return this.#textMarks(scalarId).find((entry) => entry.key === key) ?? null;
  }

  textMarkPage(
    scalarId: string,
    args: { numItems: number; cursor: string | null },
  ): TestPage<TextMark> {
    this.#requireKind("text");
    return this.#page(`text.mark.list:${scalarId}`, this.#textMarks(scalarId), args);
  }

  treePage(args: {
    parentNodeId: string | null;
    numItems: number;
    cursor: string | null;
  }): TestPage<TreeEntry> {
    this.#requireKind("tree");
    this.#requireTreeParent(args.parentNodeId);
    const values = this.#treeEntries(args.parentNodeId);
    return this.#page(`tree.child.list:${args.parentNodeId ?? "root"}`, values, args);
  }

  treeGet(id: string): TreeEntry | null {
    this.#requireKind("tree");
    const pending: (string | null)[] = [null];
    while (pending.length > 0) {
      const entries = this.#treeEntries(pending.shift()!);
      const found = entries.find((entry) => entry.id === id);
      if (found !== undefined) return found;
      pending.push(...entries.map((entry) => entry.id));
    }
    return null;
  }

  sequenceCapture(index: bigint): TestPosition {
    this.#requireKind("sequence");
    const visible = this.#sequenceVisible();
    this.#requireIndex(index, visible.length, "sequence index");
    return this.#position("sequence", index === 0n ? null : visible[Number(index) - 1]!.positionId);
  }

  sequenceLocate(position: TestPosition): bigint {
    this.#requirePosition(position, "sequence");
    if (position.id === null) return 0n;
    const { historical, winners, retracted } = this.#sequenceFacts();
    const emitted = new Set(this.#sequenceVisible().map(({ id }) => id));
    let visible = 0n;
    for (const placement of historical) {
      if (
        winners.get(placement.operation.elementId)?.operation.id === placement.operation.id &&
        !retracted.has(placement.operation.elementId) &&
        emitted.has(placement.operation.elementId)
      )
        visible += 1n;
      if (placement.operation.id === position.id) return visible;
    }
    throw new TypeError("unknown sequence position");
  }

  textCapture(index: bigint): TestPosition {
    this.#requireKind("text");
    const visible = this.#textScalars().filter((scalar) => scalar.visible);
    this.#requireIndex(index, visible.length, "text index");
    return this.#position("text", index === 0n ? null : visible[Number(index) - 1]!.id);
  }

  textLocate(position: TestPosition): bigint {
    this.#requirePosition(position, "text");
    if (position.id === null) return 0n;
    let visible = 0n;
    for (const scalar of this.#textScalars()) {
      if (scalar.visible) visible += 1n;
      if (scalar.id === position.id) return visible;
    }
    throw new TypeError("unknown text position");
  }

  treeCapture(parentNodeId: string | null, index: bigint): TestPosition {
    this.#requireKind("tree");
    this.#requireTreeParent(parentNodeId);
    const children = this.#treeEntries(parentNodeId);
    this.#requireIndex(index, children.length, "tree index");
    const positionId = index === 0n ? null : children[Number(index) - 1]!.positionId;
    return this.#position("tree", positionId, parentNodeId);
  }

  treeLocate(position: TestPosition): { parentNodeId: string | null; index: bigint } {
    this.#requirePosition(position, "tree");
    const parent = position.parentNodeId ?? null;
    this.#requireTreeParent(parent);
    if (position.id === null) return { parentNodeId: parent, index: 0n };
    const selected = this.#treeSelected();
    const hidden = this.#treeHidden(selected);
    const visibleNodes = new Set(this.#treeEntries(parent).map(({ id }) => id));
    let visible = 0n;
    for (const placement of orderedPlacements(this.#treePlacements(), parent)) {
      if (
        selected.get(placement.operation.nodeId)?.operation.id === placement.operation.id &&
        !hidden.has(placement.operation.nodeId) &&
        visibleNodes.has(placement.operation.nodeId)
      )
        visible += 1n;
      if (placement.operation.id === position.id) return { parentNodeId: parent, index: visible };
    }
    throw new TypeError("unknown tree position");
  }

  position(kind: PositionKind, id: string | null, parentNodeId?: string | null): TestPosition {
    return this.#position(kind, id, parentNodeId);
  }

  containerRef(id: string, kind: string): TestContainerRef {
    return { field: this.field, epoch: this.epoch, id, kind };
  }

  containerGet(
    ref: TestContainerRef,
  ): { state: "active"; id: string; kind: string } | { state: "dormant" } | null {
    this.#requireOpen();
    if (ref.field !== this.field || ref.epoch !== this.epoch)
      throw new TypeError("container ref belongs to another field or epoch");
    const create = this.#operations.find(
      ({ operation }) => operation.type === "containerCreate" && operation.id === ref.id,
    );
    if (create === undefined) return null;
    if (create.operation.type !== "containerCreate" || create.operation.kind !== ref.kind)
      throw new TypeError("container ref kind mismatch");
    return this.#materialized[ref.id] === undefined
      ? { state: "dormant" }
      : { state: "active", id: ref.id, kind: ref.kind };
  }

  #position(kind: PositionKind, id: string | null, parentNodeId?: string | null): TestPosition {
    return {
      field: this.field,
      epoch: this.epoch,
      containerId: this.containerId,
      kind,
      id,
      ...(kind === "tree" ? { parentNodeId: parentNodeId ?? null } : {}),
    };
  }

  #requirePosition(position: TestPosition, kind: PositionKind): void {
    this.#requireOpen();
    if (
      position.field !== this.field ||
      position.epoch !== this.epoch ||
      position.containerId !== this.containerId ||
      position.kind !== kind
    )
      throw new TypeError("position belongs to another field, epoch, container, or kind");
  }

  #page<T>(
    readKey: string,
    values: readonly T[],
    args: { numItems: number; cursor: string | null },
  ): TestPage<T> {
    const { offset, take, isDone, continueCursor } = this.#slice(readKey, values.length, args);
    return { page: values.slice(offset, offset + take), isDone, continueCursor };
  }

  #slice(
    readKey: string,
    length: number,
    args: { numItems: number; cursor: string | null },
  ): { offset: number; take: number; isDone: boolean; continueCursor: string } {
    this.#requireOpen();
    if (
      !Number.isInteger(args.numItems) ||
      args.numItems < 1 ||
      args.numItems > BINDING_MAX_PAGE_ITEMS
    ) {
      throw new RangeError(`numItems must be 1..${BINDING_MAX_PAGE_ITEMS}`);
    }
    if (args.cursor !== null && encoder.encode(args.cursor).byteLength > BINDING_MAX_CURSOR_BYTES) {
      throw new RangeError(`cursor must be at most ${BINDING_MAX_CURSOR_BYTES} UTF-8 bytes`);
    }
    let offset = 0;
    if (args.cursor !== null) {
      const cursor = this.#cursors.get(args.cursor);
      if (cursor === undefined || cursor.readKey !== readKey)
        throw new TypeError("cursor scope mismatch");
      if (cursor.generation !== this.#generation) throw new TypeError("cursor snapshot is stale");
      offset = cursor.offset;
    }
    const take = Math.min(args.numItems, Math.max(0, length - offset));
    const nextOffset = offset + take;
    if (nextOffset >= length) return { offset, take, isDone: true, continueCursor: "" };
    const token = `b${this.#handleId.toString(36)}:${(++this.#cursorCounter).toString(36)}`;
    this.#cursors.set(token, { readKey, generation: this.#generation, offset: nextOffset });
    return { offset, take, isDone: false, continueCursor: token };
  }

  #sequenceFacts(): {
    historical: SequencePlacement[];
    winners: Map<string, SequencePlacement>;
    retracted: Set<string>;
  } {
    const placements = this.#operations.filter(
      (item): item is SequencePlacement =>
        item.operation.type === "sequenceInsert" || item.operation.type === "sequenceMove",
    );
    const winners = new Map<string, SequencePlacement>();
    const retracted = new Set(
      this.#operations.flatMap(({ operation, visible }) =>
        visible && operation.type === "sequenceRetract" ? [operation.elementId] : [],
      ),
    );
    for (const placement of placements) {
      if (!placement.visible) continue;
      const prior = winners.get(placement.operation.elementId);
      if (prior === undefined || comparePriority(prior.priority, placement.priority) < 0)
        winners.set(placement.operation.elementId, placement);
    }
    return { historical: orderedPlacements(placements), winners, retracted };
  }

  #sequenceVisible(): SequenceEntry[] {
    const state = this.#state("sequence");
    const elements = array(state.elements, "materialized sequence.elements", (input, path) => {
      const element = object(input, path);
      return {
        id: text(element.id, `${path}.id`),
        value: canonical(element.value, `${path}.value`),
      };
    });
    const { winners } = this.#sequenceFacts();
    return elements.map(({ id, value }) => {
      const winner = winners.get(id);
      if (winner === undefined)
        throw new TypeError(`materialized sequence element ${id} has no placement`);
      return { id, positionId: winner.operation.id, value };
    });
  }

  #textScalars(): (Scalar & { visible: boolean })[] {
    const retracted = new Set(
      this.#operations.flatMap(({ operation, visible }) =>
        visible && operation.type === "textRetract" ? operation.scalarIds : [],
      ),
    );
    const scalars: Scalar[] = [];
    for (const item of this.#operations) {
      if (item.operation.type !== "textInsert") continue;
      let after = item.operation.afterScalarId;
      let offset = 0;
      for (const value of item.operation.text) {
        const id = `${item.operation.id}/${offset++}`;
        scalars.push({ id, value, after, priority: item.priority, authoredVisible: item.visible });
        after = id;
      }
    }
    const byAnchor = new Map<string | null, Scalar[]>();
    for (const scalar of scalars) {
      const bucket = byAnchor.get(scalar.after) ?? [];
      bucket.push(scalar);
      byAnchor.set(scalar.after, bucket);
    }
    for (const bucket of byAnchor.values())
      bucket.sort((left, right) => comparePriority(right.priority, left.priority));
    const ordered: Scalar[] = [];
    const visit = (anchor: string | null): void => {
      for (const scalar of byAnchor.get(anchor) ?? []) {
        ordered.push(scalar);
        visit(scalar.id);
      }
    };
    visit(null);
    const state = this.#state("text");
    const visibleIds = new Set(array(state.scalars, "materialized text.scalars", text));
    return ordered.map((scalar) => ({
      ...scalar,
      visible: scalar.authoredVisible && !retracted.has(scalar.id) && visibleIds.has(scalar.id),
    }));
  }

  #treePlacements(): TreePlacement[] {
    return this.#operations.filter(
      (item): item is TreePlacement =>
        item.operation.type === "treeInsert" || item.operation.type === "treeMove",
    );
  }

  #treeSelected(): Map<string, TreePlacement> {
    const selected = new Map<string, TreePlacement>();
    for (const placement of this.#treePlacements()) {
      if (!placement.visible) continue;
      const prior = selected.get(placement.operation.nodeId);
      if (prior === undefined || comparePriority(prior.priority, placement.priority) < 0)
        selected.set(placement.operation.nodeId, placement);
    }
    return selected;
  }

  #treeHidden(selected: ReadonlyMap<string, TreePlacement>): Set<string> {
    const retracted = new Set(
      this.#operations.flatMap(({ operation, visible }) =>
        visible && operation.type === "treeRetract" ? [operation.nodeId] : [],
      ),
    );
    const hidden = new Set<string>();
    for (const nodeId of selected.keys()) {
      const seen = new Set<string>();
      let cursor: string | null = nodeId;
      while (cursor !== null && !seen.has(cursor)) {
        if (retracted.has(cursor)) {
          hidden.add(nodeId);
          break;
        }
        seen.add(cursor);
        cursor = selected.get(cursor)?.operation.parentNodeId ?? null;
      }
    }
    return hidden;
  }

  #treeEntries(parentNodeId: string | null): TreeEntry[] {
    const roots = this.#state("tree").roots;
    const visit = (nodesInput: unknown, parent: string | null): TreeEntry[] =>
      array(nodesInput, "materialized tree nodes", (input, path) => {
        const node = object(input, path);
        const id = text(node.id, `${path}.id`);
        const selected = this.#treeSelected().get(id);
        if (selected === undefined)
          throw new TypeError(`materialized tree node ${id} has no placement`);
        return {
          id,
          parentNodeId: parent,
          positionId: selected.operation.id,
          value: canonical(node.value, `${path}.value`),
        };
      });
    if (parentNodeId === null) return visit(roots, null);
    const find = (nodesInput: unknown): TreeEntry[] | null => {
      const nodes = array(nodesInput, "materialized tree nodes", (input) =>
        object(input, "tree node"),
      );
      for (const node of nodes) {
        if (node.id === parentNodeId) return visit(node.children, parentNodeId);
        const nested = find(node.children);
        if (nested !== null) return nested;
      }
      return null;
    };
    return find(roots) ?? [];
  }

  #textMarks(scalarId: string): TextMark[] {
    if (!this.#textScalars().some(({ id }) => id === scalarId))
      throw new TypeError("unknown scalar identity");
    const state = this.#state("text");
    const marks = array(state.marks, "materialized text.marks", (input, path) =>
      object(input, path),
    );
    return marks
      .filter(({ item }) => item === scalarId)
      .map((mark, index) => {
        const key = text(mark.key, `materialized text.marks[${index}].key`);
        const winner = this.#winner(
          this.#operations.filter(
            ({ operation, visible }) =>
              visible &&
              operation.type === "textMarkAssign" &&
              operation.key === key &&
              operation.scalarIds.includes(scalarId),
          ),
        );
        if (winner?.operation.type !== "textMarkAssign")
          throw new TypeError("materialized mark has no assignment");
        return {
          key,
          operationId: winner.operation.id,
          value: canonical(mark.value, `materialized text.marks[${index}].value`),
        };
      });
  }

  #setValues(): CanonicalValue[] {
    return array(this.#state("set").values, "materialized set.values", canonical);
  }

  #mapEntries(): MapEntry[] {
    return array(this.#state("map").entries, "materialized map.entries", (input, path) => {
      const entry = object(input, path);
      const key = text(entry.key, `${path}.key`);
      const winner = this.#winner(
        this.#operations.filter(
          ({ operation, visible }) =>
            visible && operation.type === "mapAssign" && operation.key === key,
        ),
      );
      if (winner?.operation.type !== "mapAssign") throw new TypeError("map winner absent");
      return {
        key,
        operationId: winner.operation.id,
        value: canonical(entry.value, `${path}.value`),
      };
    });
  }

  #winner(values: readonly Located[]): Located | undefined {
    return values.reduce<Located | undefined>(
      (winner, candidate) =>
        winner === undefined || comparePriority(winner.priority, candidate.priority) < 0
          ? candidate
          : winner,
      undefined,
    );
  }

  #state(kind: string): Record<string, unknown> {
    const state = object(this.#materialized[this.containerId], `materialized.${this.containerId}`);
    if (state.kind !== kind) throw new TypeError(`container is not ${kind}`);
    return state;
  }

  #requireIndex(index: bigint, length: number, message: string): void {
    // The law admits the whole u64 order-measure range, so an index is rejected for being out of
    // range rather than for exceeding what a JS number can hold; narrowing here would make the
    // widest legal index unrepresentable, which is the narrowing the law names.
    if (typeof index !== "bigint" || index < 0n || index > BigInt(length))
      throw new RangeError(message);
  }

  #requireTreeParent(parentNodeId: string | null): void {
    if (parentNodeId === null) return;
    const known = this.#operations.some(
      ({ operation }) => operation.type === "treeInsert" && operation.nodeId === parentNodeId,
    );
    if (!known) throw new TypeError("unknown tree parent identity");
  }

  #requireKind(kind: string): void {
    this.#requireOpen();
    if (this.scenario.containers[0]?.kind !== kind) throw new TypeError(`container is not ${kind}`);
  }

  #requireOpen(): void {
    if (this.#closed) throw new TypeError("field is closed");
  }
}

export type RecoveryCause = Readonly<{ code?: string; message: string }>;
export type RecoveryStatus = Readonly<{
  lifecycle: "ready" | "closed";
  dirty: boolean;
  error: RecoveryCause | null;
  refused: number;
}>;
type RecoveryGroup = Readonly<{
  id: string;
  dependencies: readonly string[];
  bytes: string;
  value: string;
}>;
export type Refusal = Readonly<{
  id: string;
  code: GroupRejectionCode;
  cause: RecoveryCause;
}>;
export type TestRecoveryId = Readonly<{ field: string; epoch: string; id: string }>;

function retainedCause(cause: RecoveryCause): RecoveryCause {
  return Object.freeze({
    ...(cause.code === undefined ? {} : { code: cause.code }),
    message: Array.from(cause.message).slice(0, 512).join(""),
  });
}

export class TestBindingRecoverySubject {
  readonly #handleId = nextRecoveryHandle++;
  readonly #groups = new Map<string, RecoveryGroup>();
  readonly #pending = new Set<string>();
  readonly #refusals = new Map<string, Refusal>();
  readonly #statusListeners = new Set<(status: RecoveryStatus) => void>();
  readonly #valueListeners = new Set<() => void>();
  readonly #reoffers: RecoveryGroup[] = [];
  readonly #refusalCursors = new Map<string, { generation: number; offset: number }>();
  readonly #errors = new Map<string, RecoveryCause>();
  readonly #removed = new Set<string>();
  #localError: RecoveryCause | null = null;
  #nextLocalWriteFailure: RecoveryCause | null = null;
  #closed = false;
  #locallyDurable = 0;
  #nextSequence = 0;
  #refusalGeneration = 0;
  #refusalCursorCounter = 0;

  constructor(
    readonly field: string,
    readonly epoch: string,
  ) {}

  reopen(): TestBindingRecoverySubject {
    const reopened = new TestBindingRecoverySubject(this.field, this.epoch);
    for (const group of this.#groups.values()) reopened.#groups.set(group.id, group);
    for (const id of this.#pending) reopened.#pending.add(id);
    for (const [id, refusal] of this.#refusals) reopened.#refusals.set(id, refusal);
    for (const [id, cause] of this.#errors) reopened.#errors.set(id, cause);
    for (const id of this.#removed) reopened.#removed.add(id);
    reopened.#localError = this.#localError;
    reopened.#nextLocalWriteFailure = this.#nextLocalWriteFailure;
    reopened.#locallyDurable = this.#locallyDurable;
    reopened.#nextSequence = this.#nextSequence;
    return reopened;
  }

  status(): RecoveryStatus {
    return Object.freeze({
      lifecycle: this.#closed ? "closed" : "ready",
      dirty: this.#pending.size > 0,
      error: this.#errors.values().next().value ?? this.#localError,
      refused: this.#refusals.size,
    });
  }

  subscribeStatus(listener: (status: RecoveryStatus) => void): () => void {
    try {
      listener(this.status());
    } catch {}
    if (!this.#closed) this.#statusListeners.add(listener);
    return () => this.#statusListeners.delete(listener);
  }

  subscribeValue(listener: () => void): () => void {
    this.#requireOpen();
    this.#valueListeners.add(listener);
    return () => this.#valueListeners.delete(listener);
  }

  author(group: RecoveryGroup): number {
    this.#requireOpen();
    if (this.#refusals.size > 0) throw new TypeError("remove retained refusals before authoring");
    if (this.#groups.has(group.id)) throw new TypeError("duplicate group identity");
    if (!group.dependencies.every((id) => this.#groups.has(id)))
      throw new TypeError("unknown dependency");
    this.#groups.set(group.id, structuredClone(group));
    this.#pending.add(group.id);
    const sequence = ++this.#nextSequence;
    this.#locallyDurable = sequence;
    this.#publish(true);
    return sequence;
  }

  flushFence(): number {
    this.#requireOpen();
    return this.#nextSequence;
  }

  flushComplete(fence: number): void {
    this.#requireOpen();
    if (!Number.isInteger(fence) || fence < 0 || fence > this.#locallyDurable)
      throw new TypeError("invalid flush fence");
    if (this.#nextLocalWriteFailure !== null) {
      this.#localError = this.#nextLocalWriteFailure;
      this.#nextLocalWriteFailure = null;
      this.#publish(false);
      throw new TypeError(this.#localError.message);
    }
    if (this.#localError !== null) {
      this.#localError = null;
      this.#publish(false);
    }
  }

  injectLocalWriteFailure(cause: RecoveryCause): void {
    this.#requireOpen();
    this.#nextLocalWriteFailure = retainedCause(cause);
  }

  injectTransient(id: string, cause: RecoveryCause): void {
    this.#requirePending(id);
    this.#errors.set(id, retainedCause(cause));
    this.#publish(false);
  }

  injectWritable(): void {
    this.#requireOpen();
    this.#reoffers.length = 0;
    for (const id of this.#causalOrder(this.#pending))
      this.#reoffers.push(structuredClone(this.#groups.get(id)!));
    this.#errors.clear();
    this.#localError = null;
    this.#nextLocalWriteFailure = null;
    this.#publish(false);
  }

  takeReoffers(): readonly RecoveryGroup[] {
    const result = structuredClone(this.#reoffers);
    this.#reoffers.length = 0;
    return result;
  }

  injectTerminal(id: string, code: GroupRejectionCode, cause: RecoveryCause): void {
    this.#requirePending(id);
    const refused = new Set<string>([id]);
    let changed = true;
    while (changed) {
      changed = false;
      for (const candidate of this.#pending) {
        if (
          !refused.has(candidate) &&
          this.#groups.get(candidate)!.dependencies.some((dependency) => refused.has(dependency))
        ) {
          refused.add(candidate);
          changed = true;
        }
      }
    }
    for (const refusedId of refused) {
      this.#pending.delete(refusedId);
      this.#errors.delete(refusedId);
      this.#refusals.set(
        refusedId,
        Object.freeze({
          id: refusedId,
          code: refusedId === id ? code : "dependencyRejected",
          cause: retainedCause(cause),
        }),
      );
    }
    this.#refusalGeneration += 1;
    this.#publish(false);
  }

  refusalList(): readonly Refusal[] {
    this.#requireOpen();
    return Object.freeze(
      this.#reverseCausal(this.#refusals.keys()).map((id) => this.#refusals.get(id)!),
    );
  }

  refusalPage(args: { numItems: number; cursor: string | null }): TestPage<Refusal> {
    this.#requireOpen();
    if (
      !Number.isInteger(args.numItems) ||
      args.numItems < 1 ||
      args.numItems > BINDING_MAX_PAGE_ITEMS
    )
      throw new RangeError(`numItems must be 1..${BINDING_MAX_PAGE_ITEMS}`);
    if (args.cursor !== null && encoder.encode(args.cursor).byteLength > BINDING_MAX_CURSOR_BYTES)
      throw new RangeError(`cursor must be at most ${BINDING_MAX_CURSOR_BYTES} UTF-8 bytes`);
    let offset = 0;
    if (args.cursor !== null) {
      const cursor = this.#refusalCursors.get(args.cursor);
      if (cursor === undefined) throw new TypeError("cursor scope mismatch");
      if (cursor.generation !== this.#refusalGeneration)
        throw new TypeError("cursor snapshot is stale");
      offset = cursor.offset;
    }
    const values = this.refusalList();
    const page = values.slice(offset, offset + args.numItems);
    const nextOffset = offset + page.length;
    if (nextOffset >= values.length)
      return Object.freeze({ page: Object.freeze(page), isDone: true, continueCursor: "" });
    const token = `r${this.#handleId.toString(36)}:${(++this.#refusalCursorCounter).toString(36)}`;
    this.#refusalCursors.set(token, { generation: this.#refusalGeneration, offset: nextOffset });
    return Object.freeze({
      page: Object.freeze(page),
      isDone: false,
      continueCursor: token,
    });
  }

  groupId(id: string): TestRecoveryId {
    return { field: this.field, epoch: this.epoch, id };
  }

  refusalGet(identity: TestRecoveryId): Refusal | null {
    this.#requireOpen();
    const id = this.#requireIdentity(identity);
    return this.#refusals.get(id) ?? null;
  }

  refusalRemove(identity: TestRecoveryId): boolean {
    this.#requireOpen();
    const id = this.#requireIdentity(identity);
    if (!this.#refusals.has(id)) return false;
    const hasDescendant = [...this.#refusals.keys()].some((candidate) =>
      this.#groups.get(candidate)!.dependencies.includes(id),
    );
    if (hasDescendant) throw new TypeError("remove refusal descendants first");
    this.#refusals.delete(id);
    this.#groups.delete(id);
    this.#removed.add(id);
    this.#refusalGeneration += 1;
    this.#publish(true);
    return true;
  }

  settle(id: string): void {
    this.#requirePending(id);
    this.#pending.delete(id);
    this.#errors.delete(id);
    this.#publish(false);
  }

  close(): void {
    if (this.#closed) return;
    let failure: unknown;
    let failed = false;
    try {
      this.flushComplete(this.flushFence());
    } catch (error) {
      failure = error;
      failed = true;
    }
    this.#closed = true;
    this.#publish(false);
    this.#statusListeners.clear();
    this.#valueListeners.clear();
    if (failed) throw failure;
  }

  materialized(): readonly string[] {
    return Object.freeze(
      [...this.#groups.values()]
        .filter(({ id }) => !this.#removed.has(id))
        .map(({ value }) => value),
    );
  }

  #causalOrder(ids: Iterable<string>): string[] {
    const set = new Set(ids);
    const result: string[] = [];
    const visit = (id: string): void => {
      for (const dependency of this.#groups.get(id)!.dependencies)
        if (set.has(dependency) && !result.includes(dependency)) visit(dependency);
      if (!result.includes(id)) result.push(id);
    };
    for (const id of [...set].sort(compareBytes)) visit(id);
    return result;
  }

  #reverseCausal(ids: Iterable<string>): string[] {
    return this.#causalOrder(ids).reverse();
  }

  #publish(valueChanged: boolean): void {
    const snapshot = this.status();
    if (valueChanged)
      for (const listener of this.#valueListeners) {
        try {
          listener();
        } catch {}
      }
    for (const listener of this.#statusListeners) {
      try {
        listener(snapshot);
      } catch {}
    }
  }

  #requirePending(id: string): void {
    this.#requireOpen();
    if (!this.#pending.has(id)) throw new TypeError("group is not pending");
  }

  #requireIdentity(identity: TestRecoveryId): string {
    if (identity.field !== this.field || identity.epoch !== this.epoch)
      throw new TypeError("group identity belongs to another field or epoch");
    return identity.id;
  }

  #requireOpen(): void {
    if (this.#closed) throw new TypeError("field is closed");
  }
}

type StoredWriterGroup = {
  actorId: string;
  counter: bigint;
  kind: "ordinary" | "visibility";
  bodyHex: string;
};

export type WriterRecordBytes = Readonly<{
  bytesHex: string;
  byteLength: number;
  checksum: string;
}>;

type DecodedWriterRecord = Readonly<{
  actorId: string;
  nextCounter: bigint | "exhausted";
}>;

export type WriterEnvelope = Readonly<{
  id: string;
  groupId: string;
  bodyHex: string;
  byteLength: number;
  sha256: string;
}>;
export type WriterCrashSnapshot = Readonly<{
  writers: number;
  nextCounter: string | null;
  writerRecords: readonly WriterRecordBytes[];
  groupIds: readonly string[];
  envelopes: readonly WriterEnvelope[];
}>;

const MAX_WRITER_COUNTER = (1n << 64n) - 1n;
const WRITER_ENTROPY_DRAWS = 16;
const writerHandleKeys = new WeakMap<object, Readonly<{ owner: object; key: number }>>();

function writerEpoch(value: string): bigint {
  if (!/^(?:0|[1-9][0-9]*)$/.test(value)) throw new TypeError("writer epoch must be canonical u64");
  const epoch = BigInt(value);
  if (epoch > MAX_WRITER_COUNTER) throw new TypeError("writer epoch must be canonical u64");
  return epoch;
}

function writerHexBytes(hex: string): Uint8Array {
  if (!/^(?:[0-9a-f]{2})+$/.test(hex)) throw new TypeError("writer state is corrupt");
  return Uint8Array.from(hex.match(/../g)!, (pair) => Number.parseInt(pair, 16));
}

function writerHex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function writerChecksum(bytes: Uint8Array): string {
  let checksum = 0xffff_ffff;
  for (const byte of bytes) {
    checksum ^= byte;
    for (let bit = 0; bit < 8; bit += 1) {
      checksum = (checksum >>> 1) ^ (checksum & 1 ? 0xedb8_8320 : 0);
    }
  }
  return ((checksum ^ 0xffff_ffff) >>> 0).toString(16).padStart(8, "0");
}

const WRITER_SHA256_CONSTANTS = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function writerRotateRight(value: number, amount: number): number {
  return (value >>> amount) | (value << (32 - amount));
}

function writerSha256Hex(bytes: Uint8Array): string {
  const paddedLength = Math.ceil((bytes.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLength);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const paddedView = new DataView(padded.buffer);
  const bitLength = BigInt(bytes.length) * 8n;
  paddedView.setUint32(paddedLength - 8, Number(bitLength >> 32n));
  paddedView.setUint32(paddedLength - 4, Number(bitLength & 0xffff_ffffn));
  const state = new Uint32Array([
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
  ]);
  const words = new Uint32Array(64);
  for (let offset = 0; offset < paddedLength; offset += 64) {
    for (let index = 0; index < 16; index += 1) {
      words[index] = paddedView.getUint32(offset + index * 4);
    }
    for (let index = 16; index < 64; index += 1) {
      const left = words[index - 15]!;
      const right = words[index - 2]!;
      const sigma0 = writerRotateRight(left, 7) ^ writerRotateRight(left, 18) ^ (left >>> 3);
      const sigma1 = writerRotateRight(right, 17) ^ writerRotateRight(right, 19) ^ (right >>> 10);
      words[index] = (words[index - 16]! + sigma0 + words[index - 7]! + sigma1) >>> 0;
    }
    let [a, b, c, d, e, f, g, h] = state;
    for (let index = 0; index < 64; index += 1) {
      const sigma1 =
        writerRotateRight(e!, 6) ^ writerRotateRight(e!, 11) ^ writerRotateRight(e!, 25);
      const choice = (e! & f!) ^ (~e! & g!);
      const temporary1 =
        (h! + sigma1 + choice + WRITER_SHA256_CONSTANTS[index]! + words[index]!) >>> 0;
      const sigma0 =
        writerRotateRight(a!, 2) ^ writerRotateRight(a!, 13) ^ writerRotateRight(a!, 22);
      const majority = (a! & b!) ^ (a! & c!) ^ (b! & c!);
      const temporary2 = (sigma0 + majority) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d! + temporary1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temporary1 + temporary2) >>> 0;
    }
    for (const [index, value] of [a, b, c, d, e, f, g, h].entries()) {
      state[index] = (state[index]! + value!) >>> 0;
    }
  }
  const output = new Uint8Array(32);
  const view = new DataView(output.buffer);
  for (const [index, value] of state.entries()) view.setUint32(index * 4, value);
  return writerHex(output);
}

function encodeWriterRecord(record: DecodedWriterRecord): WriterRecordBytes {
  const bytes = new Uint8Array(26);
  bytes[0] = 1;
  bytes.set(writerHexBytes(record.actorId), 1);
  const exhausted = record.nextCounter === "exhausted";
  bytes[17] = exhausted ? 1 : 0;
  new DataView(bytes.buffer).setBigUint64(18, exhausted ? MAX_WRITER_COUNTER : record.nextCounter);
  return Object.freeze({
    bytesHex: writerHex(bytes),
    byteLength: bytes.length,
    checksum: writerChecksum(bytes),
  });
}

function decodeWriterRecord(record: WriterRecordBytes): DecodedWriterRecord {
  const bytes = writerHexBytes(record.bytesHex);
  if (
    record.byteLength !== 26 ||
    bytes.length !== record.byteLength ||
    !/^[0-9a-f]{8}$/.test(record.checksum) ||
    writerChecksum(bytes) !== record.checksum ||
    bytes[0] !== 1
  ) {
    throw new TypeError("writer state is corrupt");
  }
  const actorId = writerHex(bytes.subarray(1, 17));
  if (actorId === "0".repeat(32)) throw new TypeError("writer state is corrupt");
  const state = bytes[17];
  const counter = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getBigUint64(18);
  if (state === 0) return { actorId, nextCounter: counter };
  if (state === 1 && counter === MAX_WRITER_COUNTER) {
    return { actorId, nextCounter: "exhausted" };
  }
  throw new TypeError("writer state is corrupt");
}

class TestWriterIdentityHandle {
  #closed = false;
  readonly #store: TestWriterIdentityStore;

  constructor(store: TestWriterIdentityStore, owner: object, writerKey: number) {
    this.#store = store;
    writerHandleKeys.set(this, { owner, key: writerKey });
  }

  authorOrdinary(bodyHex = "00"): WriterGroup {
    this.#requireOpen();
    return this.#store.author(this, "ordinary", bodyHex);
  }

  groupVisibilityAssign(targetGroupId: string, visible: boolean): WriterVisibilityGroup {
    this.#requireOpen();
    return this.#store.assignVisibility(this, targetGroupId, visible);
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#store.closeWriter(this);
  }

  #requireOpen(): void {
    if (this.#closed || !this.#store.hasLease(this)) {
      throw new TypeError("writer handle is closed");
    }
  }
}

export class TestWriterIdentityStore {
  readonly #writers = new Map<number, WriterRecordBytes>();
  readonly #groups = new Map<string, StoredWriterGroup>();
  readonly #outbox = new Map<string, WriterEnvelope>();
  readonly #leases = new Set<number>();
  readonly #handleOwner = {};
  #nextWriterKey = 0;
  #entropyIndex = 0;

  constructor(
    readonly field: string,
    readonly epoch: string,
    readonly entropyDraws: readonly string[],
  ) {}

  reopen(): TestWriterIdentityStore {
    this.#requireHealthy();
    const reopened = new TestWriterIdentityStore(this.field, this.epoch, this.entropyDraws);
    reopened.#nextWriterKey = this.#nextWriterKey;
    reopened.#entropyIndex = this.#entropyIndex;
    for (const [key, writer] of this.#writers) {
      reopened.#writers.set(key, { ...writer });
    }
    for (const [id, group] of this.#groups) reopened.#groups.set(id, { ...group });
    for (const [id, envelope] of this.#outbox) reopened.#outbox.set(id, { ...envelope });
    return reopened;
  }

  open(): TestWriterIdentityHandle {
    this.#requireHealthy();
    let key = [...this.#writers.keys()]
      .sort((left, right) => left - right)
      .find((candidate) => !this.#leases.has(candidate));
    if (key === undefined) key = this.#createWriter();
    this.#leases.add(key);
    return new TestWriterIdentityHandle(this, this.#handleOwner, key);
  }

  openSameWriter(handle: TestWriterIdentityHandle): TestWriterIdentityHandle {
    this.#requireHealthy();
    const key = this.#key(handle);
    if (this.#leases.has(key)) throw new TypeError("writer slot is already open");
    if (!this.#writers.has(key)) throw new TypeError("writer identity is unknown");
    this.#leases.add(key);
    return new TestWriterIdentityHandle(this, this.#handleOwner, key);
  }

  author(
    handle: TestWriterIdentityHandle,
    kind: StoredWriterGroup["kind"],
    bodyHex: string,
  ): WriterGroup {
    const key = this.#key(handle);
    const group = this.#reserve(key);
    if (this.#groups.has(group.id)) throw new TypeError("group identity is already occupied");
    this.#groups.set(group.id, {
      actorId: group.id.split(":")[0]!,
      counter: BigInt(group.id.split(":")[1]!),
      kind,
      bodyHex,
    });
    return Object.freeze(group);
  }

  assignVisibility(
    handle: TestWriterIdentityHandle,
    targetGroupId: string,
    visible: boolean,
  ): WriterVisibilityGroup {
    const key = this.#key(handle);
    const writer = this.#writerWithLease(key);
    const target = this.#groups.get(targetGroupId);
    if (target?.kind !== "ordinary") {
      throw new TypeError("visibility target must be a prior ordinary group");
    }
    if (target.actorId !== writer.actorId) {
      throw new TypeError("target group belongs to another actor");
    }
    if (writer.nextCounter !== "exhausted" && target.counter >= writer.nextCounter) {
      throw new TypeError("visibility target must be a causal prior");
    }
    const group = this.author(handle, "visibility", visible ? "01" : "00");
    return Object.freeze({ ...group, targetGroupId, visible });
  }

  closeWriter(handle: TestWriterIdentityHandle): void {
    this.#leases.delete(this.#key(handle));
  }

  hasLease(handle: TestWriterIdentityHandle): boolean {
    return this.#leases.has(this.#key(handle));
  }

  setCounterForTest(handle: TestWriterIdentityHandle, counter: bigint): void {
    const key = this.#key(handle);
    const writer = this.#writerWithLease(key);
    this.#writers.set(key, encodeWriterRecord({ actorId: writer.actorId, nextCounter: counter }));
  }

  acceptExternal(
    group: WriterGroup,
    bodyHex: string,
  ): "accepted" | "duplicate" | "identityConflict" {
    const prior = this.#groups.get(group.id);
    if (prior === undefined) {
      this.#groups.set(group.id, {
        actorId: group.id.split(":")[0]!,
        counter: BigInt(group.id.split(":")[1]!),
        kind: "ordinary",
        bodyHex,
      });
      return "accepted";
    }
    return prior.bodyHex === bodyHex ? "duplicate" : "identityConflict";
  }

  corruptForTest(): void {
    const key = [...this.#writers.keys()].sort((left, right) => left - right)[0];
    if (key === undefined) throw new TypeError("writer record is required");
    const record = this.#writers.get(key)!;
    const replacement = record.bytesHex[0] === "0" ? "1" : "0";
    this.#writers.set(key, { ...record, bytesHex: replacement + record.bytesHex.slice(1) });
  }

  corruptVersionForTest(): void {
    const key = [...this.#writers.keys()].sort((left, right) => left - right)[0];
    if (key === undefined) throw new TypeError("writer record is required");
    const record = this.#writers.get(key)!;
    const bytes = writerHexBytes(record.bytesHex);
    bytes[0] = 2;
    this.#writers.set(key, {
      bytesHex: writerHex(bytes),
      byteLength: bytes.length,
      checksum: writerChecksum(bytes),
    });
  }

  loseWriterRecordForTest(): void {
    if (this.#outbox.size === 0) throw new TypeError("unresolved envelope is required");
    this.#writers.clear();
    this.#leases.clear();
  }

  evict(entropyDraws: readonly string[]): TestWriterIdentityStore {
    return new TestWriterIdentityStore(this.field, this.epoch, entropyDraws);
  }

  restore(epoch: string, entropyDraws: readonly string[]): TestWriterIdentityStore {
    if (writerEpoch(epoch) <= writerEpoch(this.epoch)) {
      throw new TypeError("restore epoch must advance as canonical u64");
    }
    return new TestWriterIdentityStore(this.field, epoch, entropyDraws);
  }

  crashAt(boundary: string, envelope: WriterEnvelope): TestWriterIdentityStore {
    if (this.#writers.size !== 0) throw new TypeError("crash fixture starts from an empty store");
    const boundaries = new Set<string>([
      "writerCreate.beforeCommit",
      "writerCreate.afterCommit",
      "counterReserve.beforeCommit",
      "counterReserve.afterCommit",
      "groupPublish.afterGroupWrite",
      "groupPublish.afterEnvelopeWrite",
      "groupPublish.afterCommit",
    ]);
    if (!boundaries.has(boundary)) throw new TypeError("unknown writer crash boundary");
    if (boundary === "writerCreate.beforeCommit") return this.reopen();
    const key = this.#createWriter();
    if (boundary === "writerCreate.afterCommit") return this.reopen();
    if (boundary === "counterReserve.beforeCommit") return this.reopen();
    const group = this.#reserveDurably(key);
    if (boundary === "counterReserve.afterCommit") return this.reopen();
    if (
      boundary === "groupPublish.afterGroupWrite" ||
      boundary === "groupPublish.afterEnvelopeWrite"
    ) {
      return this.reopen();
    }
    if (group.id !== envelope.groupId) throw new TypeError("envelope group identity is invalid");
    this.#groups.set(group.id, {
      actorId: group.id.split(":")[0]!,
      counter: BigInt(group.id.split(":")[1]!),
      kind: "ordinary",
      bodyHex: envelope.bodyHex,
    });
    this.#outbox.set(envelope.id, Object.freeze({ ...envelope }));
    return this.reopen();
  }

  snapshot(): WriterCrashSnapshot {
    const writerRecords = [...this.#writers.entries()]
      .sort(([left], [right]) => left - right)
      .map(([, record]) => Object.freeze({ ...record }));
    let nextCounter: string | null = null;
    if (writerRecords[0] !== undefined) {
      try {
        nextCounter = decodeWriterRecord(writerRecords[0]).nextCounter.toString();
      } catch {}
    }
    return Object.freeze({
      writers: this.#writers.size,
      nextCounter,
      writerRecords: Object.freeze(writerRecords),
      groupIds: Object.freeze([...this.#groups.keys()].sort()),
      envelopes: Object.freeze(
        [...this.#outbox.values()]
          .map((envelope) => Object.freeze({ ...envelope }))
          .sort((left, right) => left.id.localeCompare(right.id)),
      ),
    });
  }

  #createWriter(): number {
    const actorId = this.#drawActor();
    const key = this.#nextWriterKey++;
    this.#writers.set(key, encodeWriterRecord({ actorId, nextCounter: 0n }));
    return key;
  }

  #drawActor(): string {
    for (let attempt = 0; attempt < WRITER_ENTROPY_DRAWS; attempt += 1) {
      const actorId = this.entropyDraws[this.#entropyIndex++];
      if (actorId === undefined || !/^[0-9a-f]{32}$/.test(actorId)) {
        throw new TypeError("actor entropy exhausted");
      }
      if (actorId !== "0".repeat(32)) return actorId;
    }
    throw new TypeError("actor entropy exhausted");
  }

  #reserve(key: number): WriterGroup {
    this.#writerWithLease(key);
    return this.#reserveDurably(key);
  }

  #reserveDurably(key: number): WriterGroup {
    const writer = this.#decode(key);
    if (writer.nextCounter === "exhausted") throw new TypeError("actor counter exhausted");
    const counter = writer.nextCounter;
    this.#writers.set(
      key,
      encodeWriterRecord({
        actorId: writer.actorId,
        nextCounter: counter === MAX_WRITER_COUNTER ? "exhausted" : counter + 1n,
      }),
    );
    const id = `${writer.actorId}:${counter}`;
    return { id, operationId: `${id}:0` };
  }

  #writerWithLease(key: number): DecodedWriterRecord {
    this.#requireHealthy();
    if (!this.#writers.has(key) || !this.#leases.has(key)) {
      throw new TypeError("writer handle is closed");
    }
    return this.#decode(key);
  }

  #decode(key: number): DecodedWriterRecord {
    const record = this.#writers.get(key);
    if (record === undefined) throw new TypeError("writer state is corrupt");
    return decodeWriterRecord(record);
  }

  #key(handle: TestWriterIdentityHandle): number {
    const identity = writerHandleKeys.get(handle);
    if (identity === undefined) throw new TypeError("writer handle is opaque");
    if (identity.owner !== this.#handleOwner) {
      throw new TypeError("writer handle belongs to another store");
    }
    return identity.key;
  }

  #requireHealthy(): void {
    const actors = new Set([...this.#writers.keys()].map((key) => this.#decode(key).actorId));
    for (const envelope of this.#outbox.values()) {
      const actorId = envelope.groupId.split(":")[0]!;
      if (!actors.has(actorId)) throw new TypeError("writer state is corrupt");
    }
  }
}
