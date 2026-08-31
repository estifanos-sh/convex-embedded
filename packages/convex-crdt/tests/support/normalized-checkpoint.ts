import {
  parseScenario,
  type CanonicalValue,
  type ContainerKind,
  type Group,
  type Operation,
  type Scenario,
  type TextMarkAffinity,
} from "../../src/conformance.js";
import { evaluateReference } from "./reference.js";
import {
  computeContextRoot,
  type ContextFixture,
  type LineageDefinition,
} from "./checkpoint-candidate.js";

const testLineageDefinition = (label: string): LineageDefinition => ({
  label,
  kind: "final",
  table: "fixture",
  hostedRowId: label,
  field: "value",
});

type ReplicaRoot = { replica: string; epoch: string; frontier: string[] };
type AnchorRoot = {
  id: string;
  kind: "sequence" | "text" | "tree";
  token: string;
  side: "before" | "after";
};
type RevisionRoot = { id: string; epoch: string; frontier: string[] };
type RestoreOrigin = { revision: string; frontier: string[]; maxHeight: string };
export type ResearchRoots = {
  replicas: ReplicaRoot[];
  anchors: AnchorRoot[];
  revisions: RevisionRoot[];
  restoreOrigin: RestoreOrigin | null;
};

export type ResearchFixture = {
  format: "convex-crdt-normalized-checkpoint-candidate/v3";
  lineage: string;
  name: string;
  scenario: Scenario;
  prefixDeliveries: string[][];
  roots: ResearchRoots;
  suffixes: { name: string; delivery: string[]; expected: Record<string, unknown> }[];
  restoreFlow: {
    beforeRestore: string[];
    revision: string;
    nextEpoch: string;
    afterRestore: string[];
    stale: string;
    expected: Record<string, unknown>;
  };
};

type AdversarialCase = {
  scenario: Scenario;
  prefixDelivery: string[];
  expectedAfter: Record<string, unknown>;
};
export type AdversarialFixture = {
  format: "convex-crdt-normalized-checkpoint-adversarial/v2";
  creatorHidden: AdversarialCase & {
    suffixDelivery: string[];
    expectedBefore: Record<string, unknown>;
  };
  visibleJsonWitness: {
    suffix: string;
    expectedBefore: Record<string, unknown>;
    histories: (AdversarialCase & { name: string })[];
  };
};

type Priority = {
  height: string;
  actorId: string;
  counter: string;
  ordinal: number;
};
type RejectionCode = "staleEpoch" | "limitExceeded";
type Settlement = {
  id: string;
  lineage: string;
  actorId: string;
  fingerprint: string;
  epoch: string;
  contextRoot: string;
  height: string;
  kind: "ordinary" | "visibility";
  outcome: "applied" | "rejected";
  code?: RejectionCode;
};
type SourceSettlement = Settlement & { dependencyGroupIds: string[] };
export type CausalContext = {
  root: string;
  lineage: string;
  epoch: string;
  actors: { actorId: string; throughCounter: string; terminalHeight: string }[];
  maxHeight: string;
};
type NormalizedRoots = {
  replicas: { replica: string; epoch: string; contextRoot: string }[];
  anchors: AnchorRoot[];
  revisions: {
    id: string;
    epoch: string;
    contextRoot: string;
    semanticRoot: string;
  }[];
  restoreOrigin: {
    revision: string;
    contextRoot: string;
    semanticRoot: string;
    maxHeight: string;
  } | null;
};
type VisibilityFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  groupId: string;
  visible: boolean;
};
type ContainerFact = {
  contributor: string;
  operation: string;
  kind: ContainerKind;
  ownerOperation: string;
};
type ValueFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  containerId: string;
  value: CanonicalValue;
};
type CountFact = { contributor: string; operation: string; containerId: string; delta: string };
type SetAddFact = {
  contributor: string;
  operation: string;
  containerId: string;
  value: CanonicalValue;
};
type RetractionFact = {
  contributor: string;
  operation: string;
  containerId: string;
  subject: string;
  covers: string[];
};
type MapAssignFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  containerId: string;
  key: string;
  value: CanonicalValue;
};
type SequenceValueFact = {
  contributor: string;
  operation: string;
  containerId: string;
  elementId: string;
  value: CanonicalValue;
};
type SequencePlacementFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  containerId: string;
  elementId: string;
  afterPositionId: string | null;
};
type SequenceRetractionFact = {
  contributor: string;
  operation: string;
  containerId: string;
  elementId: string;
};
type ScalarFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  containerId: string;
  scalarId: string;
  afterScalarId: string | null;
  value: string;
};
type TextRetractionFact = {
  contributor: string;
  operation: string;
  containerId: string;
  scalarIds: string[];
};
type TextBoundary =
  | { side: "start" }
  | { side: "end" }
  | { side: "left"; scalarId: string }
  | { side: "right"; scalarId: string };
type MarkFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  containerId: string;
  scalarIds: string[];
  key: string;
  value: CanonicalValue | null;
  affinity: TextMarkAffinity;
  startAnchor: TextBoundary;
  endAnchor: TextBoundary;
};
type TreeNodeFact = {
  contributor: string;
  operation: string;
  containerId: string;
  nodeId: string;
  value: CanonicalValue;
};
type TreePlacementFact = {
  contributor: string;
  priority: Priority;
  operation: string;
  containerId: string;
  nodeId: string;
  parentNodeId: string | null;
  afterPositionId: string | null;
};
type TreeRetractionFact = {
  contributor: string;
  operation: string;
  containerId: string;
  nodeId: string;
};

export type NormalizedCheckpoint = {
  format: "convex-crdt-normalized-checkpoint-logical/v3";
  lineage: string;
  epoch: string;
  throughCursor: string;
  currentContextRoot: string;
  causalContexts: CausalContext[];
  familyDirectoryRoot: string;
  semanticRoot: string;
  rootContainers: { id: string; kind: ContainerKind }[];
  settled: Settlement[];
  visibility: VisibilityFact[];
  containers: ContainerFact[];
  values: ValueFact[];
  counts: CountFact[];
  setAdds: SetAddFact[];
  setRetracts: RetractionFact[];
  mapAssignments: MapAssignFact[];
  mapRetracts: RetractionFact[];
  sequenceValues: SequenceValueFact[];
  sequencePlacements: SequencePlacementFact[];
  sequenceRetracts: SequenceRetractionFact[];
  textScalars: ScalarFact[];
  textRetracts: TextRetractionFact[];
  textMarks: MarkFact[];
  treeNodes: TreeNodeFact[];
  treePlacements: TreePlacementFact[];
  treeRetracts: TreeRetractionFact[];
  roots: NormalizedRoots;
};

export type Delivery =
  | { status: "applied" }
  | { status: "duplicate"; settlement: "applied" | "rejected"; code?: RejectionCode }
  | {
      status: "rejected";
      code: "identityConflict" | "staleEpoch" | "missingDependency" | "limitExceeded";
    }
  | { status: "invalid"; code: string };

const MAX_U64 = (1n << 64n) - 1n;
const UTF8 = new TextEncoder();
const GROUP_FINGERPRINT_DOMAIN = UTF8.encode("convex-crdt/group-fingerprint/v1\0");
const SHA256_CONSTANTS = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function rotateRight(value: number, amount: number): number {
  return (value >>> amount) | (value << (32 - amount));
}

function sha256(bytes: Uint8Array): Uint8Array {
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
      const sigma0 = rotateRight(left, 7) ^ rotateRight(left, 18) ^ (left >>> 3);
      const sigma1 = rotateRight(right, 17) ^ rotateRight(right, 19) ^ (right >>> 10);
      words[index] = (words[index - 16]! + sigma0 + words[index - 7]! + sigma1) >>> 0;
    }
    let [a, b, c, d, e, f, g, h] = state;
    for (let index = 0; index < 64; index += 1) {
      const bigSigma1 = rotateRight(e!, 6) ^ rotateRight(e!, 11) ^ rotateRight(e!, 25);
      const choice = (e! & f!) ^ (~e! & g!);
      const temporary1 = (h! + bigSigma1 + choice + SHA256_CONSTANTS[index]! + words[index]!) >>> 0;
      const bigSigma0 = rotateRight(a!, 2) ^ rotateRight(a!, 13) ^ rotateRight(a!, 22);
      const majority = (a! & b!) ^ (a! & c!) ^ (b! & c!);
      const temporary2 = (bigSigma0 + majority) >>> 0;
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
  const outputView = new DataView(output.buffer);
  for (const [index, value] of state.entries()) outputView.setUint32(index * 4, value);
  return output;
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function actorClockKey(actorId: string): string {
  if (/^[0-9a-f]{32}$/u.test(actorId) && !/^0{32}$/u.test(actorId)) return actorId;
  return hex(sha256(UTF8.encode(`convex-crdt/logical-actor/v1\0${actorId}`))).slice(0, 32);
}

function contextFixture(
  lineage: string,
  epoch: string,
  actors: readonly CausalContext["actors"][number][],
): ContextFixture {
  return {
    name: "derived",
    lineage,
    epoch,
    entryRuns: [...actors]
      .sort((left, right) => compareText(actorClockKey(left.actorId), actorClockKey(right.actorId)))
      .map((actor) => ({
        startActorId: actorClockKey(actor.actorId),
        count: 1,
        throughCounter: actor.throughCounter,
        terminalHeight: actor.terminalHeight,
      })),
    expectedRoot: `cc1_${"0".repeat(64)}`,
  };
}

export function deriveCausalContext(
  lineage: string,
  epoch: string,
  settlements: readonly Settlement[],
): CausalContext {
  const actors = new Map<string, { throughCounter: string; terminalHeight: string }>();
  for (const settlement of settlements) {
    if (settlement.outcome !== "applied" || settlement.lineage !== lineage) continue;
    const counter = settlement.id.slice(settlement.id.lastIndexOf(":") + 1);
    const prior = actors.get(settlement.actorId);
    if (prior === undefined || BigInt(counter) > BigInt(prior.throughCounter)) {
      actors.set(settlement.actorId, {
        throughCounter: counter,
        terminalHeight: settlement.height,
      });
    }
  }
  const entries = [...actors]
    .map(([actorId, state]) => ({ actorId, ...state }))
    .sort((left, right) => compareText(actorClockKey(left.actorId), actorClockKey(right.actorId)));
  return {
    root: computeContextRoot(contextFixture(lineage, epoch, entries), [
      testLineageDefinition(lineage),
    ]),
    lineage,
    epoch,
    actors: entries,
    maxHeight: entries.reduce(
      (maximum, actor) =>
        BigInt(maximum) >= BigInt(actor.terminalHeight) ? maximum : actor.terminalHeight,
      "0",
    ),
  };
}

function contextCounter(context: CausalContext, actorId: string): string | undefined {
  return context.actors.find((actor) => actor.actorId === actorId)?.throughCounter;
}

function normalizedDigest(value: unknown): string {
  return `nc1_${hex(sha256(UTF8.encode(JSON.stringify(value))))}`;
}

export function researchGroupFingerprint(group: Group): string {
  const canonicalBytes = UTF8.encode(JSON.stringify(group));
  if (canonicalBytes.length > 0xffff_ffff) throw new RangeError("group exceeds fingerprint u32");
  const input = new Uint8Array(GROUP_FINGERPRINT_DOMAIN.length + 4 + canonicalBytes.length);
  input.set(GROUP_FINGERPRINT_DOMAIN);
  new DataView(input.buffer).setUint32(GROUP_FINGERPRINT_DOMAIN.length, canonicalBytes.length);
  input.set(canonicalBytes, GROUP_FINGERPRINT_DOMAIN.length + 4);
  return hex(sha256(input));
}

function compareText(left: string, right: string): number {
  const leftBytes = UTF8.encode(left);
  const rightBytes = UTF8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

function comparePriority(left: Priority, right: Priority): number {
  if (left.height !== right.height) return BigInt(left.height) < BigInt(right.height) ? -1 : 1;
  return (
    compareText(left.actorId, right.actorId) ||
    (BigInt(left.counter) < BigInt(right.counter)
      ? -1
      : BigInt(left.counter) > BigInt(right.counter)
        ? 1
        : 0) ||
    left.ordinal - right.ordinal
  );
}

function heightAfterDependencies(heights: readonly (string | undefined)[]): string {
  let maximum = -1n;
  for (const height of heights) {
    if (height !== undefined && BigInt(height) > maximum) maximum = BigInt(height);
  }
  const next = maximum + 1n;
  if (next > MAX_U64) throw new RangeError("causal height exceeds u64");
  return String(next);
}

function maximumHeight(heights: readonly (string | undefined)[]): string {
  let maximum = 0n;
  for (const height of heights) {
    if (height !== undefined && BigInt(height) > maximum) maximum = BigInt(height);
  }
  return String(maximum);
}

function record(value: unknown, path: string): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new TypeError(`${path} must be an object`);
  }
  return value as Record<string, unknown>;
}

function exact(value: Record<string, unknown>, keys: readonly string[], path: string): void {
  const allowed = new Set(keys);
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
  for (const key of keys) {
    if (!(key in value)) throw new TypeError(`${path}.${key} is required but absent`);
  }
}

function exactOptional(
  value: Record<string, unknown>,
  required: readonly string[],
  optional: readonly string[],
  path: string,
): void {
  const allowed = new Set([...required, ...optional]);
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
  for (const key of required) {
    if (!(key in value)) throw new TypeError(`${path}.${key} is required but absent`);
  }
}

function text(value: unknown, path: string): string {
  if (typeof value !== "string" || value.length === 0) throw new TypeError(`${path} must be text`);
  return value;
}

function textMarkAffinity(value: unknown, path: string): TextMarkAffinity {
  const item = record(value, path);
  exact(item, ["start", "end"], path);
  const start = text(item.start, `${path}.start`);
  const end = text(item.end, `${path}.end`);
  if (start !== "fixed" && start !== "expand") {
    throw new TypeError(`${path}.start must be fixed or expand`);
  }
  if (end !== "fixed" && end !== "expand") {
    throw new TypeError(`${path}.end must be fixed or expand`);
  }
  return { start, end };
}

function textBoundary(value: unknown, path: string): TextBoundary {
  const item = record(value, path);
  const side = text(item.side, `${path}.side`);
  if (side === "start" || side === "end") {
    exact(item, ["side"], path);
    return { side };
  }
  if (side === "left" || side === "right") {
    exact(item, ["side", "scalarId"], path);
    return { side, scalarId: text(item.scalarId, `${path}.scalarId`) };
  }
  throw new TypeError(`${path}.side is unknown`);
}

function decimal(value: unknown, path: string): string {
  const parsed = text(value, path);
  if (!/^(0|[1-9][0-9]*)$/u.test(parsed) || BigInt(parsed) > MAX_U64) {
    throw new TypeError(`${path} must be a canonical u64`);
  }
  return parsed;
}

function list<T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value.map((item, index) => parse(item, `${path}[${index}]`));
}

function stringList(value: unknown, path: string): string[] {
  const values = list(value, path, text);
  if (new Set(values).size !== values.length) throw new TypeError(`${path} must be unique`);
  return values;
}

function canonicalStringList(value: unknown, path: string): string[] {
  const values = stringList(value, path);
  for (let index = 1; index < values.length; index += 1) {
    if (compareText(values[index - 1]!, values[index]!) >= 0) {
      throw new TypeError(`${path} must be sorted by UTF-8 bytes`);
    }
  }
  return values;
}

function canonicalByKey<T>(values: T[], path: string, key: (value: T) => string): T[] {
  for (let index = 1; index < values.length; index += 1) {
    if (compareText(key(values[index - 1]!), key(values[index]!)) >= 0) {
      throw new TypeError(`${path} must have unique keys sorted by UTF-8 bytes`);
    }
  }
  return values;
}

function boolean(value: unknown, path: string): boolean {
  if (typeof value !== "boolean") throw new TypeError(`${path} must be a boolean`);
  return value;
}

function safeInteger(value: unknown, path: string, maximum = Number.MAX_SAFE_INTEGER): number {
  if (!Number.isSafeInteger(value) || (value as number) < 0 || (value as number) > maximum) {
    throw new TypeError(`${path} must be a non-negative safe integer at most ${maximum}`);
  }
  return value as number;
}

function containerKind(value: unknown, path: string): ContainerKind {
  if (
    value !== "register" &&
    value !== "count" &&
    value !== "set" &&
    value !== "map" &&
    value !== "sequence" &&
    value !== "text" &&
    value !== "tree"
  ) {
    throw new TypeError(`${path} is an unknown containerId kind`);
  }
  return value;
}

function decodeCanonicalValue(input: unknown, path: string): CanonicalValue {
  const value = record(input, path);
  const type = text(value.type, `${path}.type`);
  switch (type) {
    case "null":
      exact(value, ["type"], path);
      return { type };
    case "boolean":
      exact(value, ["type", "value"], path);
      return { type, value: boolean(value.value, `${path}.value`) };
    case "string":
      exact(value, ["type", "value"], path);
      if (typeof value.value !== "string") throw new TypeError(`${path}.value must be a string`);
      return { type, value: value.value };
    case "integer": {
      exact(value, ["type", "value"], path);
      const integer = text(value.value, `${path}.value`);
      if (!/^(0|-?[1-9][0-9]*)$/u.test(integer)) {
        throw new TypeError(`${path}.value must be a canonical integer`);
      }
      return { type, value: integer };
    }
    case "float": {
      exact(value, ["type", "bits"], path);
      const bits = text(value.bits, `${path}.bits`);
      if (!/^[0-9a-f]{16}$/u.test(bits))
        throw new TypeError(`${path}.bits must be 16 lowercase hex`);
      const exponent = BigInt(`0x${bits}`) & 0x7ff0000000000000n;
      const fraction = BigInt(`0x${bits}`) & 0x000fffffffffffffn;
      if (exponent === 0x7ff0000000000000n && fraction !== 0n && bits !== "7ff8000000000000") {
        throw new TypeError(`${path}.bits must use the canonical NaN`);
      }
      return { type, bits };
    }
    case "bytes": {
      exact(value, ["type", "base64"], path);
      const base64 = typeof value.base64 === "string" ? value.base64 : "";
      if (!/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/u.test(base64)) {
        throw new TypeError(`${path}.base64 must be canonical padded base64`);
      }
      return { type, base64 };
    }
    case "container":
      exact(value, ["type", "containerId", "kind"], path);
      return {
        type,
        containerId: text(value.containerId, `${path}.containerId`),
        kind: containerKind(value.kind, `${path}.kind`),
      };
    case "array":
      exact(value, ["type", "items"], path);
      return {
        type,
        items: list(value.items, `${path}.items`, decodeCanonicalValue),
      };
    case "object": {
      exact(value, ["type", "entries"], path);
      const entries = list(value.entries, `${path}.entries`, (input, entryPath) => {
        const entry = record(input, entryPath);
        exact(entry, ["key", "value"], entryPath);
        return {
          key:
            typeof entry.key === "string"
              ? entry.key
              : (() => {
                  throw new TypeError(`${entryPath}.key must be a string`);
                })(),
          value: decodeCanonicalValue(entry.value, `${entryPath}.value`),
        };
      });
      const keys = entries.map(({ key }) => key);
      if (
        new Set(keys).size !== keys.length ||
        keys.some((key, index) => index > 0 && compareText(keys[index - 1]!, key) >= 0)
      ) {
        throw new TypeError(`${path}.entries must have unique UTF-8 sorted keys`);
      }
      return { type, entries };
    }
    default:
      throw new TypeError(`${path}.type is unknown`);
  }
}

function parsePriority(input: unknown, path: string): Priority {
  const value = record(input, path);
  exact(value, ["height", "actorId", "counter", "ordinal"], path);
  return {
    height: decimal(value.height, `${path}.height`),
    actorId: text(value.actorId, `${path}.actorId`),
    counter: decimal(value.counter, `${path}.counter`),
    ordinal: safeInteger(value.ordinal, `${path}.ordinal`, 255),
  };
}

function parseRoots(input: unknown, path = "fixture.roots", requireInitial = true): ResearchRoots {
  const roots = record(input, path);
  exact(roots, ["replicas", "anchors", "revisions", "restoreOrigin"], path);
  const replicas = list(roots.replicas, `${path}.replicas`, (input, itemPath) => {
    const value = record(input, itemPath);
    exact(value, ["replica", "epoch", "frontier"], itemPath);
    return {
      replica: text(value.replica, `${itemPath}.replica`),
      epoch: decimal(value.epoch, `${itemPath}.epoch`),
      frontier: canonicalStringList(value.frontier, `${itemPath}.frontier`),
    };
  });
  const anchors: AnchorRoot[] = list(roots.anchors, `${path}.anchors`, (input, itemPath) => {
    const value = record(input, itemPath);
    exact(value, ["id", "kind", "token", "side"], itemPath);
    const kind = text(value.kind, `${itemPath}.kind`);
    const side = text(value.side, `${itemPath}.side`);
    if (kind !== "sequence" && kind !== "text" && kind !== "tree") {
      throw new TypeError(`${itemPath}.kind is unknown`);
    }
    if (side !== "before" && side !== "after") throw new TypeError(`${itemPath}.side is unknown`);
    return {
      id: text(value.id, `${itemPath}.id`),
      kind,
      token: text(value.token, `${itemPath}.token`),
      side,
    };
  });
  const revisions = list(roots.revisions, `${path}.revisions`, (input, itemPath) => {
    const value = record(input, itemPath);
    exact(value, ["id", "epoch", "frontier"], itemPath);
    return {
      id: text(value.id, `${itemPath}.id`),
      epoch: decimal(value.epoch, `${itemPath}.epoch`),
      frontier: canonicalStringList(value.frontier, `${itemPath}.frontier`),
    };
  });
  let restoreOrigin: RestoreOrigin | null = null;
  if (roots.restoreOrigin !== null) {
    if (requireInitial) throw new TypeError(`${path}.restoreOrigin must start null`);
    const origin = record(roots.restoreOrigin, `${path}.restoreOrigin`);
    exact(origin, ["revision", "frontier", "maxHeight"], `${path}.restoreOrigin`);
    restoreOrigin = {
      revision: text(origin.revision, `${path}.restoreOrigin.revision`),
      frontier: canonicalStringList(origin.frontier, `${path}.restoreOrigin.frontier`),
      maxHeight: decimal(origin.maxHeight, `${path}.restoreOrigin.maxHeight`),
    };
  }
  return {
    replicas: canonicalByKey(replicas, `${path}.replicas`, ({ replica }) => replica),
    anchors: canonicalByKey(anchors, `${path}.anchors`, ({ id }) => id),
    revisions: canonicalByKey(revisions, `${path}.revisions`, ({ id }) => id),
    restoreOrigin,
  };
}

export function decodeFixture(input: unknown): ResearchFixture {
  const value = record(input, "fixture");
  exact(
    value,
    [
      "format",
      "lineage",
      "name",
      "scenario",
      "prefixDeliveries",
      "roots",
      "suffixes",
      "restoreFlow",
    ],
    "fixture",
  );
  if (value.format !== "convex-crdt-normalized-checkpoint-candidate/v3") {
    throw new TypeError("fixture.format is unsupported");
  }
  const scenario = parseScenario(value.scenario);
  const known = new Set(scenario.groups.map(({ id }) => id));
  const delivery = (input: unknown, path: string): string[] => {
    const ids = stringList(input, path);
    if (ids.some((id) => !known.has(id))) throw new TypeError(`${path} names an unknown group`);
    return ids;
  };
  const prefixDeliveries = list(value.prefixDeliveries, "fixture.prefixDeliveries", delivery);
  if (prefixDeliveries.length < 2)
    throw new TypeError("fixture needs prefix delivery permutations");
  const suffixes = list(value.suffixes, "fixture.suffixes", (input, path) => {
    const item = record(input, path);
    exact(item, ["name", "delivery", "expected"], path);
    return {
      name: text(item.name, `${path}.name`),
      delivery: delivery(item.delivery, `${path}.delivery`),
      expected: record(item.expected, `${path}.expected`),
    };
  });
  const restore = record(value.restoreFlow, "fixture.restoreFlow");
  exact(
    restore,
    ["beforeRestore", "revision", "nextEpoch", "afterRestore", "stale", "expected"],
    "fixture.restoreFlow",
  );
  const roots = parseRoots(value.roots);
  const revision = text(restore.revision, "fixture.restoreFlow.revision");
  if (!roots.revisions.some(({ id }) => id === revision)) {
    throw new TypeError("fixture.restoreFlow.revision is unknown");
  }
  return {
    format: value.format,
    lineage: text(value.lineage, "fixture.lineage"),
    name: text(value.name, "fixture.name"),
    scenario,
    prefixDeliveries,
    roots,
    suffixes,
    restoreFlow: {
      beforeRestore: delivery(restore.beforeRestore, "fixture.restoreFlow.beforeRestore"),
      revision,
      nextEpoch: decimal(restore.nextEpoch, "fixture.restoreFlow.nextEpoch"),
      afterRestore: delivery(restore.afterRestore, "fixture.restoreFlow.afterRestore"),
      stale: delivery([restore.stale], "fixture.restoreFlow.stale")[0]!,
      expected: record(restore.expected, "fixture.restoreFlow.expected"),
    },
  };
}

export function decodeAdversarialFixture(input: unknown): AdversarialFixture {
  const value = record(input, "adversarial");
  exact(value, ["format", "creatorHidden", "visibleJsonWitness"], "adversarial");
  if (value.format !== "convex-crdt-normalized-checkpoint-adversarial/v2") {
    throw new TypeError("adversarial.format is unsupported");
  }
  const parseCase = (input: unknown, path: string, named: boolean) => {
    const item = record(input, path);
    exact(
      item,
      named
        ? ["name", "scenario", "prefixDelivery", "expectedAfter"]
        : ["scenario", "prefixDelivery", "expectedAfter", "suffixDelivery", "expectedBefore"],
      path,
    );
    const scenario = parseScenario(item.scenario);
    const known = new Set(scenario.groups.map(({ id }) => id));
    const delivery = (value: unknown, deliveryPath: string) => {
      const result = stringList(value, deliveryPath);
      if (result.some((id) => !known.has(id))) {
        throw new TypeError(`${deliveryPath} names an unknown group`);
      }
      return result;
    };
    return {
      ...(named ? { name: text(item.name, `${path}.name`) } : {}),
      scenario,
      prefixDelivery: delivery(item.prefixDelivery, `${path}.prefixDelivery`),
      expectedAfter: record(item.expectedAfter, `${path}.expectedAfter`),
      ...(!named
        ? {
            suffixDelivery: delivery(item.suffixDelivery, `${path}.suffixDelivery`),
            expectedBefore: record(item.expectedBefore, `${path}.expectedBefore`),
          }
        : {}),
    };
  };
  const creatorHidden = parseCase(
    value.creatorHidden,
    "adversarial.creatorHidden",
    false,
  ) as AdversarialFixture["creatorHidden"];
  const witness = record(value.visibleJsonWitness, "adversarial.visibleJsonWitness");
  exact(witness, ["suffix", "expectedBefore", "histories"], "adversarial.visibleJsonWitness");
  const suffix = text(witness.suffix, "adversarial.visibleJsonWitness.suffix");
  const histories = list(
    witness.histories,
    "adversarial.visibleJsonWitness.histories",
    (item, path) =>
      parseCase(item, path, true) as AdversarialFixture["visibleJsonWitness"]["histories"][number],
  );
  if (histories.length !== 2) throw new TypeError("visible JSON witness needs two histories");
  const suffixes = histories.map(({ scenario }) => {
    const group = scenario.groups.find(({ id }) => id === suffix);
    if (group === undefined) throw new TypeError("visible JSON witness suffix is absent");
    return JSON.stringify(group);
  });
  if (suffixes[0] !== suffixes[1]) {
    throw new TypeError("visible JSON witness suffix bytes must be identical");
  }
  return {
    format: value.format,
    creatorHidden,
    visibleJsonWitness: {
      suffix,
      expectedBefore: record(
        witness.expectedBefore,
        "adversarial.visibleJsonWitness.expectedBefore",
      ),
      histories,
    },
  };
}

export function emptyResearchRoots(): ResearchRoots {
  return {
    replicas: [],
    anchors: [],
    revisions: [],
    restoreOrigin: null,
  };
}

function assertCanonicalArray<T>(items: T[], path: string): T[] {
  for (let index = 1; index < items.length; index += 1) {
    if (compareText(JSON.stringify(items[index - 1]), JSON.stringify(items[index])) >= 0) {
      throw new TypeError(`${path} must be canonically sorted and unique`);
    }
  }
  return items;
}

function parseCommon(input: unknown, path: string, fields: readonly string[]) {
  const value = record(input, path);
  exact(value, fields, path);
  return value;
}

function parseRetractionFact(input: unknown, path: string): RetractionFact {
  const value = parseCommon(input, path, [
    "contributor",
    "operation",
    "containerId",
    "subject",
    "covers",
  ]);
  return {
    contributor: text(value.contributor, `${path}.contributor`),
    operation: text(value.operation, `${path}.operation`),
    containerId: text(value.containerId, `${path}.containerId`),
    subject: text(value.subject, `${path}.subject`),
    covers: canonicalStringList(value.covers, `${path}.covers`),
  };
}

function digestRoot(input: unknown, path: string, prefix: "cc1_" | "nc1_"): string {
  const value = text(input, path);
  if (!new RegExp(`^${prefix}[0-9a-f]{64}$`, "u").test(value)) {
    throw new TypeError(`${path} must be a ${prefix} digest`);
  }
  return value;
}

function parseCausalContext(input: unknown, path: string): CausalContext {
  const value = record(input, path);
  exact(value, ["root", "lineage", "epoch", "actors", "maxHeight"], path);
  const lineage = text(value.lineage, `${path}.lineage`);
  const epoch = decimal(value.epoch, `${path}.epoch`);
  const actors = list(value.actors, `${path}.actors`, (input, actorPath) => {
    const actor = record(input, actorPath);
    exact(actor, ["actorId", "throughCounter", "terminalHeight"], actorPath);
    return {
      actorId: text(actor.actorId, `${actorPath}.actorId`),
      throughCounter: decimal(actor.throughCounter, `${actorPath}.throughCounter`),
      terminalHeight: decimal(actor.terminalHeight, `${actorPath}.terminalHeight`),
    };
  });
  const keys = actors.map(({ actorId }) => actorClockKey(actorId));
  if (keys.some((key, index) => index > 0 && compareText(keys[index - 1]!, key) >= 0)) {
    throw new TypeError(`${path}.actors must be actor-key sorted and unique`);
  }
  const context: CausalContext = {
    root: digestRoot(value.root, `${path}.root`, "cc1_"),
    lineage,
    epoch,
    actors,
    maxHeight: decimal(value.maxHeight, `${path}.maxHeight`),
  };
  const expectedRoot = computeContextRoot(contextFixture(lineage, epoch, actors), [
    testLineageDefinition(lineage),
  ]);
  const expectedHeight = actors.reduce(
    (maximum, actor) =>
      BigInt(maximum) >= BigInt(actor.terminalHeight) ? maximum : actor.terminalHeight,
    "0",
  );
  if (context.root !== expectedRoot || context.maxHeight !== expectedHeight) {
    throw new TypeError(`${path} has a forged root or maximum height`);
  }
  return context;
}

function parseNormalizedRoots(input: unknown, path: string): NormalizedRoots {
  const value = record(input, path);
  exact(value, ["replicas", "anchors", "revisions", "restoreOrigin"], path);
  const replicas = list(value.replicas, `${path}.replicas`, (input, itemPath) => {
    const item = record(input, itemPath);
    exact(item, ["replica", "epoch", "contextRoot"], itemPath);
    return {
      replica: text(item.replica, `${itemPath}.replica`),
      epoch: decimal(item.epoch, `${itemPath}.epoch`),
      contextRoot: digestRoot(item.contextRoot, `${itemPath}.contextRoot`, "cc1_"),
    };
  });
  const anchors = list(value.anchors, `${path}.anchors`, (input, itemPath): AnchorRoot => {
    const item = record(input, itemPath);
    exact(item, ["id", "kind", "token", "side"], itemPath);
    const kind = text(item.kind, `${itemPath}.kind`);
    const side = text(item.side, `${itemPath}.side`);
    if (kind !== "sequence" && kind !== "text" && kind !== "tree") {
      throw new TypeError(`${itemPath}.kind is unknown`);
    }
    if (side !== "before" && side !== "after") throw new TypeError(`${itemPath}.side is unknown`);
    return {
      id: text(item.id, `${itemPath}.id`),
      kind,
      token: text(item.token, `${itemPath}.token`),
      side,
    };
  });
  const revisions = list(value.revisions, `${path}.revisions`, (input, itemPath) => {
    const item = record(input, itemPath);
    exact(item, ["id", "epoch", "contextRoot", "semanticRoot"], itemPath);
    return {
      id: text(item.id, `${itemPath}.id`),
      epoch: decimal(item.epoch, `${itemPath}.epoch`),
      contextRoot: digestRoot(item.contextRoot, `${itemPath}.contextRoot`, "cc1_"),
      semanticRoot: digestRoot(item.semanticRoot, `${itemPath}.semanticRoot`, "nc1_"),
    };
  });
  let restoreOrigin: NormalizedRoots["restoreOrigin"] = null;
  if (value.restoreOrigin !== null) {
    const item = record(value.restoreOrigin, `${path}.restoreOrigin`);
    exact(item, ["revision", "contextRoot", "semanticRoot", "maxHeight"], `${path}.restoreOrigin`);
    restoreOrigin = {
      revision: text(item.revision, `${path}.restoreOrigin.revision`),
      contextRoot: digestRoot(item.contextRoot, `${path}.restoreOrigin.contextRoot`, "cc1_"),
      semanticRoot: digestRoot(item.semanticRoot, `${path}.restoreOrigin.semanticRoot`, "nc1_"),
      maxHeight: decimal(item.maxHeight, `${path}.restoreOrigin.maxHeight`),
    };
  }
  return {
    replicas: canonicalByKey(replicas, `${path}.replicas`, ({ replica }) => replica),
    anchors: canonicalByKey(anchors, `${path}.anchors`, ({ id }) => id),
    revisions: canonicalByKey(revisions, `${path}.revisions`, ({ id }) => id),
    restoreOrigin,
  };
}

/** Strictly decode the test-only logical checkpoint at the source-deletion boundary. */
export function decodeCheckpoint(input: unknown): NormalizedCheckpoint {
  const value = record(input, "checkpoint");
  const families = [
    "settled",
    "visibility",
    "containers",
    "values",
    "counts",
    "setAdds",
    "setRetracts",
    "mapAssignments",
    "mapRetracts",
    "sequenceValues",
    "sequencePlacements",
    "sequenceRetracts",
    "textScalars",
    "textRetracts",
    "textMarks",
    "treeNodes",
    "treePlacements",
    "treeRetracts",
  ] as const;
  exact(
    value,
    [
      "format",
      "lineage",
      "epoch",
      "throughCursor",
      "currentContextRoot",
      "causalContexts",
      "familyDirectoryRoot",
      "semanticRoot",
      "rootContainers",
      ...families,
      "roots",
    ],
    "checkpoint",
  );
  if (value.format !== "convex-crdt-normalized-checkpoint-logical/v3") {
    throw new TypeError("checkpoint.format is unsupported");
  }
  const lineage = text(value.lineage, "checkpoint.lineage");
  const epoch = decimal(value.epoch, "checkpoint.epoch");
  const causalContexts = assertCanonicalArray(
    list(value.causalContexts, "checkpoint.causalContexts", parseCausalContext),
    "checkpoint.causalContexts",
  );
  const rootContainers = assertCanonicalArray(
    list(value.rootContainers, "checkpoint.rootContainers", (input, path) => {
      const item = parseCommon(input, path, ["id", "kind"]);
      return {
        id: text(item.id, `${path}.id`),
        kind: containerKind(item.kind, `${path}.kind`),
      };
    }),
    "checkpoint.rootContainers",
  );

  const settled = assertCanonicalArray(
    list(value.settled, "checkpoint.settled", (input, path): Settlement => {
      const item = record(input, path);
      exactOptional(
        item,
        [
          "id",
          "lineage",
          "actorId",
          "fingerprint",
          "epoch",
          "contextRoot",
          "height",
          "kind",
          "outcome",
        ],
        ["code"],
        path,
      );
      const kind = text(item.kind, `${path}.kind`);
      const outcome = text(item.outcome, `${path}.outcome`);
      if (kind !== "ordinary" && kind !== "visibility") {
        throw new TypeError(`${path}.kind is unknown`);
      }
      if (outcome !== "applied" && outcome !== "rejected") {
        throw new TypeError(`${path}.outcome is unknown`);
      }
      if (outcome === "applied" && "code" in item) {
        throw new TypeError(`${path}.code is forbidden for an applied settlement`);
      }
      if (outcome === "rejected" && item.code !== "staleEpoch" && item.code !== "limitExceeded") {
        throw new TypeError(`${path}.code must be staleEpoch or limitExceeded`);
      }
      return {
        id: text(item.id, `${path}.id`),
        lineage: text(item.lineage, `${path}.lineage`),
        actorId: text(item.actorId, `${path}.actorId`),
        fingerprint: (() => {
          const fingerprint = text(item.fingerprint, `${path}.fingerprint`);
          if (!/^[0-9a-f]{64}$/u.test(fingerprint)) {
            throw new TypeError(`${path}.fingerprint must be lowercase SHA-256`);
          }
          return fingerprint;
        })(),
        epoch: decimal(item.epoch, `${path}.epoch`),
        contextRoot: digestRoot(item.contextRoot, `${path}.contextRoot`, "cc1_"),
        height: decimal(item.height, `${path}.height`),
        kind,
        outcome,
        ...(outcome === "rejected" ? { code: item.code as RejectionCode } : {}),
      };
    }),
    "checkpoint.settled",
  );

  const visibility = assertCanonicalArray(
    list(value.visibility, "checkpoint.visibility", (input, path): VisibilityFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "priority",
        "operation",
        "groupId",
        "visible",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        priority: parsePriority(item.priority, `${path}.priority`),
        operation: text(item.operation, `${path}.operation`),
        groupId: text(item.groupId, `${path}.groupId`),
        visible: boolean(item.visible, `${path}.visible`),
      };
    }),
    "checkpoint.visibility",
  );
  const containers = assertCanonicalArray(
    list(value.containers, "checkpoint.containers", (input, path): ContainerFact => {
      const item = parseCommon(input, path, ["contributor", "operation", "kind", "ownerOperation"]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        kind: containerKind(item.kind, `${path}.kind`),
        ownerOperation: text(item.ownerOperation, `${path}.ownerOperation`),
      };
    }),
    "checkpoint.containers",
  );
  const values = assertCanonicalArray(
    list(value.values, "checkpoint.values", (input, path): ValueFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "priority",
        "operation",
        "containerId",
        "value",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        priority: parsePriority(item.priority, `${path}.priority`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        value: decodeCanonicalValue(item.value, `${path}.value`),
      };
    }),
    "checkpoint.values",
  );
  const counts = assertCanonicalArray(
    list(value.counts, "checkpoint.counts", (input, path): CountFact => {
      const item = parseCommon(input, path, ["contributor", "operation", "containerId", "delta"]);
      const delta = text(item.delta, `${path}.delta`);
      if (!/^(0|-?[1-9][0-9]*)$/u.test(delta))
        throw new TypeError(`${path}.delta is not canonical`);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        delta,
      };
    }),
    "checkpoint.counts",
  );
  const setAdds = assertCanonicalArray(
    list(value.setAdds, "checkpoint.setAdds", (input, path): SetAddFact => {
      const item = parseCommon(input, path, ["contributor", "operation", "containerId", "value"]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        value: decodeCanonicalValue(item.value, `${path}.value`),
      };
    }),
    "checkpoint.setAdds",
  );
  const setRetracts = assertCanonicalArray(
    list(value.setRetracts, "checkpoint.setRetracts", parseRetractionFact),
    "checkpoint.setRetracts",
  );
  const mapAssignments = assertCanonicalArray(
    list(value.mapAssignments, "checkpoint.mapAssignments", (input, path): MapAssignFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "priority",
        "operation",
        "containerId",
        "key",
        "value",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        priority: parsePriority(item.priority, `${path}.priority`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        key:
          typeof item.key === "string"
            ? item.key
            : (() => {
                throw new TypeError(`${path}.key must be a string`);
              })(),
        value: decodeCanonicalValue(item.value, `${path}.value`),
      };
    }),
    "checkpoint.mapAssignments",
  );
  const mapRetracts = assertCanonicalArray(
    list(value.mapRetracts, "checkpoint.mapRetracts", parseRetractionFact),
    "checkpoint.mapRetracts",
  );
  const sequenceValues = assertCanonicalArray(
    list(value.sequenceValues, "checkpoint.sequenceValues", (input, path): SequenceValueFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "operation",
        "containerId",
        "elementId",
        "value",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        elementId: text(item.elementId, `${path}.elementId`),
        value: decodeCanonicalValue(item.value, `${path}.value`),
      };
    }),
    "checkpoint.sequenceValues",
  );
  const sequencePlacements = assertCanonicalArray(
    list(
      value.sequencePlacements,
      "checkpoint.sequencePlacements",
      (input, path): SequencePlacementFact => {
        const item = parseCommon(input, path, [
          "contributor",
          "priority",
          "operation",
          "containerId",
          "elementId",
          "afterPositionId",
        ]);
        return {
          contributor: text(item.contributor, `${path}.contributor`),
          priority: parsePriority(item.priority, `${path}.priority`),
          operation: text(item.operation, `${path}.operation`),
          containerId: text(item.containerId, `${path}.containerId`),
          elementId: text(item.elementId, `${path}.elementId`),
          afterPositionId:
            item.afterPositionId === null
              ? null
              : text(item.afterPositionId, `${path}.afterPositionId`),
        };
      },
    ),
    "checkpoint.sequencePlacements",
  );
  const sequenceRetracts = assertCanonicalArray(
    list(
      value.sequenceRetracts,
      "checkpoint.sequenceRetracts",
      (input, path): SequenceRetractionFact => {
        const item = parseCommon(input, path, [
          "contributor",
          "operation",
          "containerId",
          "elementId",
        ]);
        return {
          contributor: text(item.contributor, `${path}.contributor`),
          operation: text(item.operation, `${path}.operation`),
          containerId: text(item.containerId, `${path}.containerId`),
          elementId: text(item.elementId, `${path}.elementId`),
        };
      },
    ),
    "checkpoint.sequenceRetracts",
  );
  const textScalars = assertCanonicalArray(
    list(value.textScalars, "checkpoint.textScalars", (input, path): ScalarFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "priority",
        "operation",
        "containerId",
        "scalarId",
        "afterScalarId",
        "value",
      ]);
      const scalar = typeof item.value === "string" ? Array.from(item.value) : [];
      if (scalar.length !== 1) throw new TypeError(`${path}.value must be one Unicode scalar`);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        priority: parsePriority(item.priority, `${path}.priority`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        scalarId: text(item.scalarId, `${path}.scalarId`),
        afterScalarId:
          item.afterScalarId === null ? null : text(item.afterScalarId, `${path}.afterScalarId`),
        value: scalar[0]!,
      };
    }),
    "checkpoint.textScalars",
  );
  const textRetracts = assertCanonicalArray(
    list(value.textRetracts, "checkpoint.textRetracts", (input, path): TextRetractionFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "operation",
        "containerId",
        "scalarIds",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        scalarIds: canonicalStringList(item.scalarIds, `${path}.scalarIds`),
      };
    }),
    "checkpoint.textRetracts",
  );
  const textMarks = assertCanonicalArray(
    list(value.textMarks, "checkpoint.textMarks", (input, path): MarkFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "priority",
        "operation",
        "containerId",
        "scalarIds",
        "key",
        "value",
        "affinity",
        "startAnchor",
        "endAnchor",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        priority: parsePriority(item.priority, `${path}.priority`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        scalarIds: canonicalStringList(item.scalarIds, `${path}.scalarIds`),
        key: text(item.key, `${path}.key`),
        value: item.value === null ? null : decodeCanonicalValue(item.value, `${path}.value`),
        affinity: textMarkAffinity(item.affinity, `${path}.affinity`),
        startAnchor: textBoundary(item.startAnchor, `${path}.startAnchor`),
        endAnchor: textBoundary(item.endAnchor, `${path}.endAnchor`),
      };
    }),
    "checkpoint.textMarks",
  );
  const treeNodes = assertCanonicalArray(
    list(value.treeNodes, "checkpoint.treeNodes", (input, path): TreeNodeFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "operation",
        "containerId",
        "nodeId",
        "value",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        nodeId: text(item.nodeId, `${path}.nodeId`),
        value: decodeCanonicalValue(item.value, `${path}.value`),
      };
    }),
    "checkpoint.treeNodes",
  );
  const treePlacements = assertCanonicalArray(
    list(value.treePlacements, "checkpoint.treePlacements", (input, path): TreePlacementFact => {
      const item = parseCommon(input, path, [
        "contributor",
        "priority",
        "operation",
        "containerId",
        "nodeId",
        "parentNodeId",
        "afterPositionId",
      ]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        priority: parsePriority(item.priority, `${path}.priority`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        nodeId: text(item.nodeId, `${path}.nodeId`),
        parentNodeId:
          item.parentNodeId === null ? null : text(item.parentNodeId, `${path}.parentNodeId`),
        afterPositionId:
          item.afterPositionId === null
            ? null
            : text(item.afterPositionId, `${path}.afterPositionId`),
      };
    }),
    "checkpoint.treePlacements",
  );
  const treeRetracts = assertCanonicalArray(
    list(value.treeRetracts, "checkpoint.treeRetracts", (input, path): TreeRetractionFact => {
      const item = parseCommon(input, path, ["contributor", "operation", "containerId", "nodeId"]);
      return {
        contributor: text(item.contributor, `${path}.contributor`),
        operation: text(item.operation, `${path}.operation`),
        containerId: text(item.containerId, `${path}.containerId`),
        nodeId: text(item.nodeId, `${path}.nodeId`),
      };
    }),
    "checkpoint.treeRetracts",
  );

  const checkpoint: NormalizedCheckpoint = {
    format: value.format,
    lineage,
    epoch,
    throughCursor: decimal(value.throughCursor, "checkpoint.throughCursor"),
    currentContextRoot: digestRoot(
      value.currentContextRoot,
      "checkpoint.currentContextRoot",
      "cc1_",
    ),
    causalContexts,
    familyDirectoryRoot: digestRoot(
      value.familyDirectoryRoot,
      "checkpoint.familyDirectoryRoot",
      "nc1_",
    ),
    semanticRoot: digestRoot(value.semanticRoot, "checkpoint.semanticRoot", "nc1_"),
    rootContainers,
    settled,
    visibility,
    containers,
    values,
    counts,
    setAdds,
    setRetracts,
    mapAssignments,
    mapRetracts,
    sequenceValues,
    sequencePlacements,
    sequenceRetracts,
    textScalars,
    textRetracts,
    textMarks,
    treeNodes,
    treePlacements,
    treeRetracts,
    roots: parseNormalizedRoots(value.roots, "checkpoint.roots"),
  };
  assertCheckpointIntegrity(checkpoint);
  return checkpoint;
}

function uniqueIndex<T>(
  items: readonly T[],
  key: (item: T) => string,
  path: string,
): Map<string, T> {
  const index = new Map<string, T>();
  for (const item of items) {
    const id = key(item);
    if (index.has(id)) throw new TypeError(`${path} has duplicate semantic key ${id}`);
    index.set(id, item);
  }
  return index;
}

function assertCheckpointIntegrity(checkpoint: NormalizedCheckpoint): void {
  const settled = uniqueIndex(checkpoint.settled, ({ id }) => id, "checkpoint.settled");
  const contexts = uniqueIndex(
    checkpoint.causalContexts,
    ({ root }) => root,
    "checkpoint.causalContexts",
  );
  if (!contexts.has(checkpoint.currentContextRoot)) {
    throw new TypeError("checkpoint.currentContextRoot is unknown");
  }
  for (const context of checkpoint.causalContexts) {
    if (context.lineage !== checkpoint.lineage) {
      throw new TypeError(`context ${context.root} has the wrong lineage`);
    }
    if (
      deriveCausalContext(
        context.lineage,
        context.epoch,
        context.actors.map((actor) => ({
          id: `${actor.actorId}:${actor.throughCounter}`,
          lineage: context.lineage,
          actorId: actor.actorId,
          fingerprint: "context-integrity",
          epoch: context.epoch,
          contextRoot: context.root,
          height: actor.terminalHeight,
          kind: "ordinary",
          outcome: "applied",
        })),
      ).root !== context.root
    ) {
      throw new TypeError(`context ${context.root} has a forged canonical root`);
    }
  }
  const currentContext = contexts.get(checkpoint.currentContextRoot)!;
  if (currentContext.epoch !== checkpoint.epoch) {
    throw new TypeError("checkpoint.currentContextRoot has the wrong epoch");
  }
  const roots = uniqueIndex(checkpoint.rootContainers, ({ id }) => id, "checkpoint.rootContainers");
  const dynamic = uniqueIndex(
    checkpoint.containers,
    ({ operation }) => operation,
    "checkpoint.containers",
  );
  const sequenceValues = uniqueIndex(
    checkpoint.sequenceValues,
    ({ elementId }) => elementId,
    "checkpoint.sequenceValues",
  );
  const scalars = uniqueIndex(
    checkpoint.textScalars,
    ({ scalarId }) => scalarId,
    "checkpoint.textScalars",
  );
  const treeNodes = uniqueIndex(
    checkpoint.treeNodes,
    ({ nodeId }) => nodeId,
    "checkpoint.treeNodes",
  );
  uniqueIndex(checkpoint.roots.replicas, ({ replica }) => replica, "checkpoint.roots.replicas");
  uniqueIndex(checkpoint.roots.anchors, ({ id }) => id, "checkpoint.roots.anchors");
  const revisions = uniqueIndex(
    checkpoint.roots.revisions,
    ({ id }) => id,
    "checkpoint.roots.revisions",
  );
  for (const id of dynamic.keys()) {
    if (roots.has(id)) throw new TypeError(`dynamic containerId ${id} aliases a root containerId`);
  }

  for (const settlement of checkpoint.settled) {
    const separator = settlement.id.lastIndexOf(":");
    const counter = separator < 0 ? "" : settlement.id.slice(separator + 1);
    if (
      settlement.id.slice(0, separator) !== settlement.actorId ||
      decimal(counter, settlement.id) !== counter
    ) {
      throw new TypeError(`settlement ${settlement.id} does not match actorId and counter`);
    }
    if (settlement.lineage !== checkpoint.lineage) {
      throw new TypeError(`settlement ${settlement.id} has the wrong lineage`);
    }
    const context = contexts.get(settlement.contextRoot);
    if (
      context === undefined ||
      context.lineage !== settlement.lineage ||
      context.epoch !== settlement.epoch
    ) {
      throw new TypeError(`settlement ${settlement.id} has an unknown or foreign context`);
    }
    const expectedHeight =
      context.actors.length === 0 ? "0" : String(BigInt(context.maxHeight) + 1n);
    if (settlement.height !== expectedHeight) {
      throw new TypeError(`settlement ${settlement.id} has forged height`);
    }
  }

  const closureCache = new Map<string, Set<string>>();
  const closure = (id: string): Set<string> => {
    const cached = closureCache.get(id);
    if (cached !== undefined) return cached;
    const result = new Set<string>();
    closureCache.set(id, result);
    const settlement = settled.get(id);
    if (settlement === undefined) throw new TypeError(`causal settlement ${id} is absent`);
    const context = contexts.get(settlement.contextRoot)!;
    for (const dependency of checkpoint.settled) {
      const through = contextCounter(context, dependency.actorId);
      const dependencyCounter = dependency.id.slice(dependency.id.lastIndexOf(":") + 1);
      if (
        dependency.outcome === "applied" &&
        dependency.lineage === settlement.lineage &&
        through !== undefined &&
        BigInt(dependencyCounter) <= BigInt(through)
      ) {
        result.add(dependency.id);
      }
    }
    return result;
  };
  for (const settlement of checkpoint.settled) closure(settlement.id);

  type OperationClass =
    | "container"
    | "value"
    | "count"
    | "setAdd"
    | "setRetract"
    | "mapAssign"
    | "mapRetract"
    | "sequenceValue"
    | "sequencePlacement"
    | "sequenceRetract"
    | "textScalar"
    | "textRetract"
    | "textMark"
    | "treeNode"
    | "treePlacement"
    | "treeRetract"
    | "visibility";
  const operations = new Map<
    string,
    { contributor: string; classes: Map<OperationClass, number>; ordinal: number }
  >();
  const operationOrdinal = (operation: string, contributor: string): number => {
    const prefix = `${contributor}:`;
    if (!operation.startsWith(prefix))
      throw new TypeError(`operation ${operation} mismatches contributor`);
    const ordinalText = operation.slice(prefix.length);
    if (!/^(0|[1-9][0-9]*)$/u.test(ordinalText))
      throw new TypeError(`operation ${operation} is not canonical`);
    const ordinal = Number(ordinalText);
    if (!Number.isSafeInteger(ordinal) || ordinal > 255)
      throw new TypeError(`operation ${operation} exceeds u8`);
    return ordinal;
  };
  const register = (
    fact: { contributor: string; operation: string },
    operationClass: OperationClass,
    priority?: Priority,
  ) => {
    const settlement = settled.get(fact.contributor);
    if (settlement?.outcome !== "applied") {
      throw new TypeError(`fact ${fact.operation} has absent or rejected contributor`);
    }
    const ordinal = operationOrdinal(fact.operation, fact.contributor);
    if (
      priority !== undefined &&
      (priority.height !== settlement.height ||
        priority.actorId !== settlement.actorId ||
        priority.counter !== settlement.id.slice(settlement.id.lastIndexOf(":") + 1) ||
        priority.ordinal !== ordinal)
    ) {
      throw new TypeError(`fact ${fact.operation} has incoherent priority`);
    }
    const prior = operations.get(fact.operation);
    if (prior !== undefined && prior.contributor !== fact.contributor) {
      throw new TypeError(`operation ${fact.operation} has multiple contributors`);
    }
    const entry = prior ?? { contributor: fact.contributor, classes: new Map(), ordinal };
    entry.classes.set(operationClass, (entry.classes.get(operationClass) ?? 0) + 1);
    operations.set(fact.operation, entry);
  };
  for (const fact of checkpoint.visibility) register(fact, "visibility", fact.priority);
  for (const fact of checkpoint.containers) register(fact, "container");
  for (const fact of checkpoint.values) register(fact, "value", fact.priority);
  for (const fact of checkpoint.counts) register(fact, "count");
  for (const fact of checkpoint.setAdds) register(fact, "setAdd");
  for (const fact of checkpoint.setRetracts) register(fact, "setRetract");
  for (const fact of checkpoint.mapAssignments) register(fact, "mapAssign", fact.priority);
  for (const fact of checkpoint.mapRetracts) register(fact, "mapRetract");
  for (const fact of checkpoint.sequenceValues) register(fact, "sequenceValue");
  for (const fact of checkpoint.sequencePlacements)
    register(fact, "sequencePlacement", fact.priority);
  for (const fact of checkpoint.sequenceRetracts) register(fact, "sequenceRetract");
  for (const fact of checkpoint.textScalars) register(fact, "textScalar", fact.priority);
  for (const fact of checkpoint.textRetracts) register(fact, "textRetract");
  for (const fact of checkpoint.textMarks) register(fact, "textMark", fact.priority);
  for (const fact of checkpoint.treeNodes) register(fact, "treeNode");
  for (const fact of checkpoint.treePlacements) register(fact, "treePlacement", fact.priority);
  for (const fact of checkpoint.treeRetracts) register(fact, "treeRetract");

  const allowedPairs = new Set(["sequencePlacement,sequenceValue", "treeNode,treePlacement"]);
  const ordinals = new Map<string, Set<number>>();
  for (const [operation, entry] of operations) {
    const classes = [...entry.classes.keys()].sort().join(",");
    const repeated = [...entry.classes].filter(([, count]) => count !== 1);
    if (
      (entry.classes.size > 1 && !allowedPairs.has(classes)) ||
      repeated.some(([kind]) => kind !== "textScalar")
    ) {
      throw new TypeError(`operation ${operation} aliases incompatible fact classes`);
    }
    const groupOrdinals = ordinals.get(entry.contributor) ?? new Set<number>();
    groupOrdinals.add(entry.ordinal);
    ordinals.set(entry.contributor, groupOrdinals);
  }
  for (const settlement of checkpoint.settled.filter(({ outcome }) => outcome === "applied")) {
    const groupOrdinals = [...(ordinals.get(settlement.id) ?? [])].sort((a, b) => a - b);
    if (groupOrdinals.length === 0 || groupOrdinals.some((ordinal, index) => ordinal !== index)) {
      throw new TypeError(`settlement ${settlement.id} has a noncontiguous operation fact set`);
    }
    const classes = [...operations.values()]
      .filter(({ contributor }) => contributor === settlement.id)
      .flatMap(({ classes }) => [...classes.keys()]);
    const visibilityOnly = classes.every((kind) => kind === "visibility");
    if ((settlement.kind === "visibility") !== visibilityOnly) {
      throw new TypeError(`settlement ${settlement.id} kind contradicts its facts`);
    }
  }

  const allContainers = new Map<string, ContainerKind>(
    checkpoint.rootContainers.map(({ id, kind }) => [id, kind]),
  );
  for (const fact of checkpoint.containers) allContainers.set(fact.operation, fact.kind);
  const requireContainerKind = (containerId: string, kind: ContainerKind, operation: string) => {
    if (allContainers.get(containerId) !== kind) {
      throw new TypeError(`fact ${operation} uses ${containerId} as the wrong containerId kind`);
    }
  };
  for (const fact of checkpoint.values)
    requireContainerKind(fact.containerId, "register", fact.operation);
  for (const fact of checkpoint.counts)
    requireContainerKind(fact.containerId, "count", fact.operation);
  for (const fact of [...checkpoint.setAdds, ...checkpoint.setRetracts])
    requireContainerKind(fact.containerId, "set", fact.operation);
  for (const fact of [...checkpoint.mapAssignments, ...checkpoint.mapRetracts])
    requireContainerKind(fact.containerId, "map", fact.operation);
  for (const fact of [
    ...checkpoint.sequenceValues,
    ...checkpoint.sequencePlacements,
    ...checkpoint.sequenceRetracts,
  ])
    requireContainerKind(fact.containerId, "sequence", fact.operation);
  for (const fact of [
    ...checkpoint.textScalars,
    ...checkpoint.textRetracts,
    ...checkpoint.textMarks,
  ])
    requireContainerKind(fact.containerId, "text", fact.operation);
  for (const fact of [
    ...checkpoint.treeNodes,
    ...checkpoint.treePlacements,
    ...checkpoint.treeRetracts,
  ])
    requireContainerKind(fact.containerId, "tree", fact.operation);

  const validateValue = (value: CanonicalValue, operation: string): void => {
    if (value.type === "container") {
      if (allContainers.get(value.containerId) !== value.kind) {
        throw new TypeError(`fact ${operation} has a dangling containerId value`);
      }
    } else if (value.type === "array") {
      for (const item of value.items) validateValue(item, operation);
    } else if (value.type === "object") {
      for (const entry of value.entries) validateValue(entry.value, operation);
    }
  };
  for (const fact of [
    ...checkpoint.values,
    ...checkpoint.setAdds,
    ...checkpoint.mapAssignments,
    ...checkpoint.sequenceValues,
    ...checkpoint.treeNodes,
  ])
    validateValue(fact.value, fact.operation);
  for (const fact of checkpoint.textMarks)
    if (fact.value !== null) validateValue(fact.value, fact.operation);
  const mapAssignments = uniqueIndex(
    checkpoint.mapAssignments,
    ({ operation }) => operation,
    "checkpoint.mapAssignments.operation",
  );
  for (const fact of checkpoint.containers) {
    const owner = mapAssignments.get(fact.ownerOperation);
    if (
      owner?.value.type !== "container" ||
      owner.value.containerId !== fact.operation ||
      owner.value.kind !== fact.kind
    ) {
      throw new TypeError(`dynamic containerId ${fact.operation} has no exact map owner link`);
    }
  }

  const isCausal = (sourceOperation: string, targetOperation: string): boolean => {
    const source = operations.get(sourceOperation);
    const groupId = operations.get(targetOperation);
    if (source === undefined || groupId === undefined) return false;
    return (
      closure(source.contributor).has(groupId.contributor) ||
      (source.contributor === groupId.contributor && groupId.ordinal < source.ordinal)
    );
  };
  const sequencePlacements = uniqueIndex(
    checkpoint.sequencePlacements,
    ({ operation }) => operation,
    "checkpoint.sequencePlacements.operation",
  );
  for (const fact of checkpoint.sequenceValues) {
    if (
      fact.elementId !== fact.operation ||
      sequencePlacements.get(fact.operation)?.containerId !== fact.containerId
    ) {
      throw new TypeError(`sequence insertion ${fact.operation} lacks its paired placement`);
    }
  }
  for (const fact of checkpoint.sequencePlacements) {
    const value = sequenceValues.get(fact.elementId);
    if (
      value?.containerId !== fact.containerId ||
      (!isCausal(fact.operation, value.operation) && fact.operation !== value.operation)
    ) {
      throw new TypeError(`sequence placement ${fact.operation} has a dangling elementId`);
    }
    if (fact.afterPositionId !== null) {
      const anchor = sequencePlacements.get(fact.afterPositionId);
      if (anchor?.containerId !== fact.containerId || !isCausal(fact.operation, anchor.operation)) {
        throw new TypeError(`sequence placement ${fact.operation} has a dangling anchor`);
      }
    }
  }
  for (const fact of checkpoint.sequenceRetracts) {
    const value = sequenceValues.get(fact.elementId);
    if (value?.containerId !== fact.containerId || !isCausal(fact.operation, value.operation)) {
      throw new TypeError(`sequence retraction ${fact.operation} has a dangling elementId`);
    }
  }

  const scalarOperations = new Map<string, ScalarFact[]>();
  for (const fact of checkpoint.textScalars) {
    const items = scalarOperations.get(fact.operation) ?? [];
    items.push(fact);
    scalarOperations.set(fact.operation, items);
    if (fact.afterScalarId !== null) {
      const anchor = scalars.get(fact.afterScalarId);
      if (
        anchor?.containerId !== fact.containerId ||
        (anchor.operation !== fact.operation && !isCausal(fact.operation, anchor.operation))
      ) {
        throw new TypeError(`text scalar ${fact.scalarId} has a dangling anchor`);
      }
    }
  }
  for (const [operation, facts] of scalarOperations) {
    const ordered = [...facts].sort(
      (left, right) =>
        Number(left.scalarId.slice(left.scalarId.lastIndexOf("/") + 1)) -
        Number(right.scalarId.slice(right.scalarId.lastIndexOf("/") + 1)),
    );
    if (ordered.some((fact, index) => fact.scalarId !== `${operation}/${index}`)) {
      throw new TypeError(`text insertion ${operation} has noncontiguous scalar identities`);
    }
  }
  for (const fact of [...checkpoint.textRetracts, ...checkpoint.textMarks]) {
    for (const scalar of fact.scalarIds) {
      const groupId = scalars.get(scalar);
      if (
        groupId?.containerId !== fact.containerId ||
        !isCausal(fact.operation, groupId.operation)
      ) {
        throw new TypeError(`text fact ${fact.operation} has a dangling scalar`);
      }
    }
  }

  const treePlacements = uniqueIndex(
    checkpoint.treePlacements,
    ({ operation }) => operation,
    "checkpoint.treePlacements.operation",
  );
  for (const fact of checkpoint.treeNodes) {
    if (
      fact.nodeId !== fact.operation ||
      treePlacements.get(fact.operation)?.containerId !== fact.containerId
    ) {
      throw new TypeError(`tree insertion ${fact.operation} lacks its paired placement`);
    }
  }
  for (const fact of checkpoint.treePlacements) {
    const nodeId = treeNodes.get(fact.nodeId);
    if (
      nodeId?.containerId !== fact.containerId ||
      (fact.operation !== nodeId.operation && !isCausal(fact.operation, nodeId.operation))
    ) {
      throw new TypeError(`tree placement ${fact.operation} has a dangling nodeId`);
    }
    if (fact.parentNodeId !== null) {
      const parentNodeId = treeNodes.get(fact.parentNodeId);
      if (
        parentNodeId?.containerId !== fact.containerId ||
        !isCausal(fact.operation, parentNodeId.operation)
      ) {
        throw new TypeError(`tree placement ${fact.operation} has a dangling parentNodeId`);
      }
    }
    if (fact.afterPositionId !== null) {
      const anchor = treePlacements.get(fact.afterPositionId);
      if (
        anchor?.containerId !== fact.containerId ||
        anchor.parentNodeId !== fact.parentNodeId ||
        !isCausal(fact.operation, anchor.operation)
      ) {
        throw new TypeError(`tree placement ${fact.operation} has a dangling sibling anchor`);
      }
    }
  }
  for (const fact of checkpoint.treeRetracts) {
    const nodeId = treeNodes.get(fact.nodeId);
    if (nodeId?.containerId !== fact.containerId || !isCausal(fact.operation, nodeId.operation)) {
      throw new TypeError(`tree retraction ${fact.operation} has a dangling nodeId`);
    }
  }

  const setAdds = uniqueIndex(
    checkpoint.setAdds,
    ({ operation }) => operation,
    "checkpoint.setAdds.operation",
  );
  for (const fact of checkpoint.setRetracts) {
    for (const covered of fact.covers) {
      const add = setAdds.get(covered);
      if (
        add?.containerId !== fact.containerId ||
        canonicalValue(add.value) !== fact.subject ||
        !isCausal(fact.operation, add.operation)
      ) {
        throw new TypeError(`set retraction ${fact.operation} has invalid coverage`);
      }
    }
  }
  for (const fact of checkpoint.mapRetracts) {
    for (const covered of fact.covers) {
      const assignment = mapAssignments.get(covered);
      if (
        assignment?.containerId !== fact.containerId ||
        assignment.key !== fact.subject ||
        !isCausal(fact.operation, assignment.operation)
      ) {
        throw new TypeError(`map retraction ${fact.operation} has invalid coverage`);
      }
    }
  }
  for (const fact of checkpoint.visibility) {
    const groupId = settled.get(fact.groupId);
    if (
      groupId?.outcome !== "applied" ||
      groupId.kind !== "ordinary" ||
      groupId.actorId !== settled.get(fact.contributor)?.actorId ||
      !closure(fact.contributor).has(fact.groupId)
    ) {
      throw new TypeError(`visibility fact ${fact.operation} has invalid groupId`);
    }
  }

  const requireContext = (root: string, epoch: string, path: string) => {
    const context = contexts.get(root);
    if (context === undefined) throw new TypeError(`${path} names unknown context ${root}`);
    if (context.epoch !== epoch) throw new TypeError(`${path} context has the wrong epoch`);
  };
  for (const root of checkpoint.roots.replicas)
    requireContext(root.contextRoot, root.epoch, `replica ${root.replica}`);
  for (const root of checkpoint.roots.revisions)
    requireContext(root.contextRoot, root.epoch, `revision ${root.id}`);
  for (const anchor of checkpoint.roots.anchors) {
    const present =
      anchor.kind === "sequence"
        ? sequencePlacements.has(anchor.token)
        : anchor.kind === "text"
          ? scalars.has(anchor.token)
          : treePlacements.has(anchor.token);
    if (!present) throw new TypeError(`anchor ${anchor.id} names absent topology`);
  }
  const origin = checkpoint.roots.restoreOrigin;
  if (origin !== null) {
    const revision = revisions.get(origin.revision);
    if (
      revision === undefined ||
      revision.contextRoot !== origin.contextRoot ||
      revision.semanticRoot !== origin.semanticRoot
    ) {
      throw new TypeError("restore origin does not match its revision root");
    }
    const context = contexts.get(origin.contextRoot);
    if (context === undefined || origin.maxHeight !== context.maxHeight) {
      throw new TypeError("restore origin maxHeight is forged");
    }
  }
}

function canonicalGroup(group: Group): string {
  return researchGroupFingerprint(group);
}

function validateFutureGroupShape(group: Group): void {
  const value = record(group, "futureGroup");
  exact(
    value,
    ["id", "actorId", "counter", "epoch", "dependencyGroupIds", "operations"],
    "futureGroup",
  );
  const actorId = text(value.actorId, "futureGroup.actorId");
  if (actorId.includes(":")) throw new TypeError("futureGroup.actorId must not contain a colon");
  const counter = decimal(value.counter, "futureGroup.counter");
  if (value.id !== `${actorId}:${counter}`)
    throw new TypeError("futureGroup.id must match actorId and counter");
  decimal(value.epoch, "futureGroup.epoch");
  stringList(value.dependencyGroupIds, "futureGroup.dependencyGroupIds");
  if (!Array.isArray(value.operations))
    throw new TypeError("futureGroup.operations must be an array");
  let visibility = 0;
  for (const [ordinal, input] of value.operations.entries()) {
    if (ordinal > 255) throw new TypeError("futureGroup operation ordinal exceeds u8");
    const path = `futureGroup.operations[${ordinal}]`;
    const operation = record(input, path);
    const type = text(operation.type, `${path}.type`);
    const id = text(operation.id, `${path}.id`);
    if (id !== `${value.id}:${ordinal}`) throw new TypeError(`${path}.id is not canonical`);
    const inContainer = (keys: string[]) => {
      exact(operation, ["type", "id", "containerId", ...keys], path);
      text(operation.containerId, `${path}.containerId`);
    };
    const nullable = (item: unknown, itemPath: string) =>
      item === null ? null : text(item, itemPath);
    switch (type) {
      case "containerCreate": {
        exact(operation, ["type", "id", "kind", "owner"], path);
        containerKind(operation.kind, `${path}.kind`);
        const owner = record(operation.owner, `${path}.owner`);
        exact(owner, ["operationId", "path"], `${path}.owner`);
        text(owner.operationId, `${path}.owner.operationId`);
        if (!Array.isArray(owner.path)) throw new TypeError(`${path}.owner.path must be an array`);
        for (const [index, segmentInput] of owner.path.entries()) {
          const segmentPath = `${path}.owner.path[${index}]`;
          const segment = record(segmentInput, segmentPath);
          if ("key" in segment) {
            exact(segment, ["key"], segmentPath);
            if (typeof segment.key !== "string")
              throw new TypeError(`${segmentPath}.key must be a string`);
          } else {
            exact(segment, ["index"], segmentPath);
            decimal(segment.index, `${segmentPath}.index`);
          }
        }
        break;
      }
      case "registerAssign":
      case "setAdd":
      case "setRetract":
        inContainer(["value"]);
        decodeCanonicalValue(operation.value, `${path}.value`);
        break;
      case "countAdd": {
        inContainer(["delta"]);
        const delta = text(operation.delta, `${path}.delta`);
        if (!/^(0|-?[1-9][0-9]*)$/u.test(delta))
          throw new TypeError(`${path}.delta is not canonical`);
        break;
      }
      case "mapAssign":
        inContainer(["key", "value"]);
        if (typeof operation.key !== "string") throw new TypeError(`${path}.key must be a string`);
        decodeCanonicalValue(operation.value, `${path}.value`);
        break;
      case "mapRetract":
        inContainer(["key"]);
        if (typeof operation.key !== "string") throw new TypeError(`${path}.key must be a string`);
        break;
      case "sequenceInsert":
        inContainer(["elementId", "afterPositionId", "value"]);
        text(operation.elementId, `${path}.elementId`);
        nullable(operation.afterPositionId, `${path}.afterPositionId`);
        decodeCanonicalValue(operation.value, `${path}.value`);
        break;
      case "sequenceMove":
        inContainer(["elementId", "afterPositionId"]);
        text(operation.elementId, `${path}.elementId`);
        nullable(operation.afterPositionId, `${path}.afterPositionId`);
        break;
      case "sequenceRetract":
        inContainer(["elementId"]);
        text(operation.elementId, `${path}.elementId`);
        break;
      case "textInsert":
        inContainer(["afterScalarId", "text"]);
        nullable(operation.afterScalarId, `${path}.afterScalarId`);
        if (typeof operation.text !== "string" || operation.text.length === 0) {
          throw new TypeError(`${path}.text must be nonempty`);
        }
        break;
      case "textRetract":
        inContainer(["scalarIds"]);
        stringList(operation.scalarIds, `${path}.scalarIds`);
        break;
      case "textMarkAssign":
        inContainer(["scalarIds", "key", "value", "affinity"]);
        stringList(operation.scalarIds, `${path}.scalarIds`);
        text(operation.key, `${path}.key`);
        decodeCanonicalValue(operation.value, `${path}.value`);
        textMarkAffinity(operation.affinity, `${path}.affinity`);
        break;
      case "textMarkRetract":
        inContainer(["scalarIds", "key", "affinity"]);
        stringList(operation.scalarIds, `${path}.scalarIds`);
        text(operation.key, `${path}.key`);
        textMarkAffinity(operation.affinity, `${path}.affinity`);
        break;
      case "treeInsert":
        inContainer(["nodeId", "parentNodeId", "afterPositionId", "value"]);
        text(operation.nodeId, `${path}.nodeId`);
        nullable(operation.parentNodeId, `${path}.parentNodeId`);
        nullable(operation.afterPositionId, `${path}.afterPositionId`);
        decodeCanonicalValue(operation.value, `${path}.value`);
        break;
      case "treeMove":
        inContainer(["nodeId", "parentNodeId", "afterPositionId"]);
        text(operation.nodeId, `${path}.nodeId`);
        nullable(operation.parentNodeId, `${path}.parentNodeId`);
        nullable(operation.afterPositionId, `${path}.afterPositionId`);
        break;
      case "treeRetract":
        inContainer(["nodeId"]);
        text(operation.nodeId, `${path}.nodeId`);
        break;
      case "groupVisibilityAssign":
        exact(operation, ["type", "id", "groupId", "visible"], path);
        text(operation.groupId, `${path}.groupId`);
        boolean(operation.visible, `${path}.visible`);
        visibility += 1;
        break;
      default:
        throw new TypeError(`${path}.type is unknown`);
    }
  }
  if (visibility > 0 && (visibility !== 1 || visibility !== value.operations.length)) {
    throw new TypeError("futureGroup mixes visibility and ordinary operations");
  }
}

function groupOrdinal(operation: Operation): number {
  return Number(operation.id.slice(operation.id.lastIndexOf(":") + 1));
}

function canonicalValue(value: CanonicalValue): string {
  return JSON.stringify(value);
}

function factKey(value: unknown): string {
  return JSON.stringify(value);
}

function sorted<T>(values: readonly T[]): T[] {
  return [...values].sort((left, right) => compareText(factKey(left), factKey(right)));
}

function clone<T>(value: T): T {
  return structuredClone(value);
}

function semanticScenario(template: Scenario, groups: Group[], epoch: string): Scenario {
  return {
    format: "convex-crdt-scenario/v1",
    law: template.law,
    name: template.name,
    epoch,
    containers: clone(template.containers),
    groups,
    deliveries: [],
    prefixes: [],
    expected: {},
  };
}

function rejection(prior: Pick<Settlement, "outcome" | "code">): Delivery {
  return prior.outcome === "applied"
    ? { status: "duplicate", settlement: "applied" }
    : { status: "duplicate", settlement: "rejected", code: prior.code };
}

export class SourceBodyOracle {
  #epoch: string;
  readonly #template: Scenario;
  readonly #roots: ResearchRoots;
  readonly #sourceBodies = new Map<string, Group>();
  readonly #settled = new Map<string, SourceSettlement>();
  #originGroups = new Set<string>();

  constructor(scenario: Scenario, roots: ResearchRoots) {
    this.#epoch = scenario.epoch;
    this.#template = clone(scenario);
    this.#roots = clone(roots);
  }

  deliver(group: Group): Delivery {
    const fingerprint = canonicalGroup(group);
    const prior = this.#settled.get(group.id);
    if (prior !== undefined) {
      return prior.fingerprint === fingerprint
        ? rejection(prior)
        : { status: "rejected", code: "identityConflict" };
    }
    if (group.epoch !== this.#epoch) {
      this.#settled.set(group.id, this.settlement(group, fingerprint, "rejected", "staleEpoch"));
      return { status: "rejected", code: "staleEpoch" };
    }
    if (!group.dependencyGroupIds.every((id) => this.dependencyAvailable(id))) {
      return { status: "rejected", code: "missingDependency" };
    }

    const staged = [...this.#sourceBodies.values(), clone(group)];
    try {
      parseScenario(semanticScenario(this.#template, staged, this.#epoch));
    } catch (error) {
      return { status: "invalid", code: error instanceof Error ? error.message : String(error) };
    }
    this.#sourceBodies.set(group.id, clone(group));
    this.#settled.set(group.id, this.settlement(group, fingerprint, "applied"));
    return { status: "applied" };
  }

  restore(revisionId: string, nextEpoch: string): void {
    const revision = this.#roots.revisions.find(({ id }) => id === revisionId);
    if (revision === undefined) throw new Error(`unknown revision ${revisionId}`);
    this.#originGroups = this.causalClosure(revision.frontier);
    this.#epoch = nextEpoch;
    this.#roots.restoreOrigin = {
      revision: revisionId,
      frontier: [...revision.frontier],
      maxHeight: maximumHeight([...this.#originGroups].map((id) => this.#settled.get(id)?.height)),
    };
  }

  observe(): Record<string, unknown> {
    const active = [...this.#sourceBodies.values()].filter(
      (group) => group.epoch === this.#epoch || this.#originGroups.has(group.id),
    );
    const projected = active.map((group) => ({ ...clone(group), epoch: this.#epoch }));
    const scenario = semanticScenario(this.#template, projected, this.#epoch);
    return evaluateReference(
      scenario,
      projected.map(({ id }) => id),
    );
  }

  roots(): ResearchRoots {
    return clone(this.#roots);
  }

  sourceBodyCount(): number {
    return this.#sourceBodies.size;
  }

  private dependencyAvailable(id: string): boolean {
    const settlement = this.#settled.get(id);
    return (
      settlement?.outcome === "applied" &&
      (settlement.epoch === this.#epoch || this.#originGroups.has(id))
    );
  }

  private settlement(
    group: Group,
    fingerprint: string,
    outcome: "applied" | "rejected",
    code?: RejectionCode,
  ): SourceSettlement {
    const height = heightAfterDependencies(
      group.dependencyGroupIds.map((dependency) => this.#settled.get(dependency)?.height),
    );
    return {
      id: group.id,
      lineage: "source-body-oracle",
      actorId: group.actorId,
      fingerprint,
      epoch: group.epoch,
      contextRoot: "source-body-oracle",
      dependencyGroupIds: [...group.dependencyGroupIds].sort(compareText),
      height,
      kind: group.operations.every(({ type }) => type === "groupVisibilityAssign")
        ? "visibility"
        : "ordinary",
      outcome,
      ...(code === undefined ? {} : { code }),
    };
  }

  private causalClosure(frontier: readonly string[]): Set<string> {
    const result = new Set<string>();
    const visit = (id: string): void => {
      if (result.has(id)) return;
      const settlement = this.#settled.get(id);
      if (settlement?.outcome !== "applied") throw new Error(`revision frontier ${id} is absent`);
      result.add(id);
      for (const dependency of settlement.dependencyGroupIds) visit(dependency);
    };
    for (const id of frontier) visit(id);
    return result;
  }
}

class CoverageLimitExceeded extends Error {}

class FactState {
  readonly lineage: string;
  epoch: string;
  throughCursor: bigint;
  originGroups: Set<string>;
  readonly causalContexts: Map<string, CausalContext>;
  readonly rootContainers: Map<string, ContainerKind>;
  readonly settled: Map<string, Settlement>;
  readonly visibility: VisibilityFact[];
  readonly containers: ContainerFact[];
  readonly values: ValueFact[];
  readonly counts: CountFact[];
  readonly setAdds: SetAddFact[];
  readonly setRetracts: RetractionFact[];
  readonly mapAssignments: MapAssignFact[];
  readonly mapRetracts: RetractionFact[];
  readonly sequenceValues: SequenceValueFact[];
  readonly sequencePlacements: SequencePlacementFact[];
  readonly sequenceRetracts: SequenceRetractionFact[];
  readonly textScalars: ScalarFact[];
  readonly textRetracts: TextRetractionFact[];
  readonly textMarks: MarkFact[];
  readonly treeNodes: TreeNodeFact[];
  readonly treePlacements: TreePlacementFact[];
  readonly treeRetracts: TreeRetractionFact[];
  roots: NormalizedRoots;
  readonly revisionFrontiers: Map<string, { epoch: string; frontier: string[] }>;

  constructor(
    checkpoint: NormalizedCheckpoint,
    revisionFrontiers: Map<string, { epoch: string; frontier: string[] }> = new Map(),
  ) {
    this.lineage = checkpoint.lineage;
    this.epoch = checkpoint.epoch;
    this.throughCursor = BigInt(checkpoint.throughCursor);
    this.originGroups = new Set();
    this.causalContexts = new Map(
      checkpoint.causalContexts.map((context) => [context.root, clone(context)]),
    );
    this.rootContainers = new Map(checkpoint.rootContainers.map(({ id, kind }) => [id, kind]));
    this.settled = new Map(checkpoint.settled.map((item) => [item.id, clone(item)]));
    this.visibility = clone(checkpoint.visibility);
    this.containers = clone(checkpoint.containers);
    this.values = clone(checkpoint.values);
    this.counts = clone(checkpoint.counts);
    this.setAdds = clone(checkpoint.setAdds);
    this.setRetracts = clone(checkpoint.setRetracts);
    this.mapAssignments = clone(checkpoint.mapAssignments);
    this.mapRetracts = clone(checkpoint.mapRetracts);
    this.sequenceValues = clone(checkpoint.sequenceValues);
    this.sequencePlacements = clone(checkpoint.sequencePlacements);
    this.sequenceRetracts = clone(checkpoint.sequenceRetracts);
    this.textScalars = clone(checkpoint.textScalars);
    this.textRetracts = clone(checkpoint.textRetracts);
    this.textMarks = clone(checkpoint.textMarks);
    this.treeNodes = clone(checkpoint.treeNodes);
    this.treePlacements = clone(checkpoint.treePlacements);
    this.treeRetracts = clone(checkpoint.treeRetracts);
    this.roots = clone(checkpoint.roots);
    this.revisionFrontiers = new Map(revisionFrontiers);
    const origin = checkpoint.roots.restoreOrigin;
    if (origin !== null) this.originGroups = this.membersOf(origin.contextRoot);
  }

  static empty(scenario: Scenario, roots: ResearchRoots, lineage: string): FactState {
    const emptyContext = deriveCausalContext(lineage, scenario.epoch, []);
    return new FactState(
      {
        format: "convex-crdt-normalized-checkpoint-logical/v3",
        lineage,
        epoch: scenario.epoch,
        throughCursor: "0",
        currentContextRoot: emptyContext.root,
        causalContexts: [emptyContext],
        familyDirectoryRoot: `nc1_${"0".repeat(64)}`,
        semanticRoot: `nc1_${"0".repeat(64)}`,
        rootContainers: clone(scenario.containers),
        settled: [],
        visibility: [],
        containers: [],
        values: [],
        counts: [],
        setAdds: [],
        setRetracts: [],
        mapAssignments: [],
        mapRetracts: [],
        sequenceValues: [],
        sequencePlacements: [],
        sequenceRetracts: [],
        textScalars: [],
        textRetracts: [],
        textMarks: [],
        treeNodes: [],
        treePlacements: [],
        treeRetracts: [],
        roots: {
          replicas: [],
          anchors: clone(roots.anchors),
          revisions: [],
          restoreOrigin: null,
        },
      },
      new Map(roots.revisions.map((revision) => [revision.id, clone(revision)])),
    );
  }

  checkpoint(): NormalizedCheckpoint {
    const current = this.contextForMembers(
      [...this.settled.values()]
        .filter(
          (settlement) =>
            settlement.outcome === "applied" &&
            (settlement.epoch === this.epoch || this.originGroups.has(settlement.id)),
        )
        .map(({ id }) => id),
      this.epoch,
    );
    const revisions =
      this.revisionFrontiers.size === 0
        ? clone(this.roots.revisions)
        : [...this.revisionFrontiers]
            .flatMap(([id, revision]) => {
              if (
                revision.frontier.some(
                  (groupId) => this.settled.get(groupId)?.outcome !== "applied",
                )
              ) {
                return [];
              }
              const context = this.contextForMembers(
                this.causalClosure(revision.frontier),
                revision.epoch,
              );
              return [
                {
                  id,
                  epoch: revision.epoch,
                  contextRoot: context.root,
                  semanticRoot: this.semanticSnapshotRoot(context.root),
                },
              ];
            })
            .sort((left, right) => compareText(left.id, right.id));
    this.roots.revisions = revisions;
    const families = {
      settled: [...this.settled.values()].map(clone).sort((a, b) => compareText(a.id, b.id)),
      visibility: sorted(this.visibility),
      containers: sorted(this.containers),
      values: sorted(this.values),
      counts: sorted(this.counts),
      setAdds: sorted(this.setAdds),
      setRetracts: sorted(this.setRetracts),
      mapAssignments: sorted(this.mapAssignments),
      mapRetracts: sorted(this.mapRetracts),
      sequenceValues: sorted(this.sequenceValues),
      sequencePlacements: sorted(this.sequencePlacements),
      sequenceRetracts: sorted(this.sequenceRetracts),
      textScalars: sorted(this.textScalars),
      textRetracts: sorted(this.textRetracts),
      textMarks: sorted(this.textMarks),
      treeNodes: sorted(this.treeNodes),
      treePlacements: sorted(this.treePlacements),
      treeRetracts: sorted(this.treeRetracts),
    };
    const familyDirectoryRoot = normalizedDigest(
      Object.entries(families).map(([name, facts]) => [name, normalizedDigest(facts)]),
    );
    const retainedContextRoots = new Set([
      current.root,
      ...families.settled.map(({ contextRoot }) => contextRoot),
      ...this.roots.replicas.map(({ contextRoot }) => contextRoot),
      ...this.roots.revisions.map(({ contextRoot }) => contextRoot),
      ...(this.roots.restoreOrigin === null ? [] : [this.roots.restoreOrigin.contextRoot]),
    ]);
    const base = {
      format: "convex-crdt-normalized-checkpoint-logical/v3" as const,
      lineage: this.lineage,
      epoch: this.epoch,
      throughCursor: this.throughCursor.toString(),
      currentContextRoot: current.root,
      causalContexts: [...this.causalContexts.values()]
        .filter(({ root }) => retainedContextRoots.has(root))
        .map(clone)
        .sort((left, right) => compareText(left.root, right.root)),
      familyDirectoryRoot,
      rootContainers: [...this.rootContainers]
        .map(([id, kind]) => ({ id, kind }))
        .sort((a, b) => compareText(a.id, b.id)),
      ...families,
      roots: clone(this.roots),
    };
    return { ...base, semanticRoot: normalizedDigest(base) };
  }

  deliver(group: Group): Delivery {
    const fingerprint = canonicalGroup(group);
    const prior = this.settled.get(group.id);
    if (prior !== undefined) {
      return prior.fingerprint === fingerprint
        ? rejection(prior)
        : { status: "rejected", code: "identityConflict" };
    }
    if (group.epoch !== this.epoch) {
      this.settled.set(group.id, this.makeSettlement(group, fingerprint, "rejected", "staleEpoch"));
      this.throughCursor += 1n;
      return { status: "rejected", code: "staleEpoch" };
    }
    if (!group.dependencyGroupIds.every((id) => this.dependencyAvailable(id))) {
      return { status: "rejected", code: "missingDependency" };
    }
    const actorAdmission = this.actorAdmission(group);
    if (actorAdmission !== null) return { status: "invalid", code: actorAdmission };
    const staged = new FactState(this.checkpoint(), this.revisionFrontiers);
    try {
      staged.apply(group);
    } catch (error) {
      if (error instanceof CoverageLimitExceeded) {
        const rejected = new FactState(this.checkpoint(), this.revisionFrontiers);
        rejected.settled.set(
          group.id,
          rejected.makeSettlement(group, fingerprint, "rejected", "limitExceeded"),
        );
        rejected.throughCursor += 1n;
        this.replace(rejected);
        return { status: "rejected", code: "limitExceeded" };
      }
      return { status: "invalid", code: error instanceof Error ? error.message : String(error) };
    }
    staged.settled.set(group.id, staged.makeSettlement(group, fingerprint, "applied"));
    staged.throughCursor += 1n;
    this.replace(staged);
    return { status: "applied" };
  }

  restore(revisionId: string, nextEpoch: string): void {
    const revision = this.roots.revisions.find(({ id }) => id === revisionId);
    if (revision === undefined) throw new Error(`unknown revision ${revisionId}`);
    this.originGroups = this.membersOf(revision.contextRoot);
    this.epoch = nextEpoch;
    const originContext = this.causalContexts.get(revision.contextRoot)!;
    this.roots.restoreOrigin = {
      revision: revisionId,
      contextRoot: revision.contextRoot,
      semanticRoot: revision.semanticRoot,
      maxHeight: originContext.maxHeight,
    };
  }

  observe(): Record<string, unknown> {
    const activeContainers = this.activeContainers();
    return Object.fromEntries(
      [...activeContainers]
        .sort(compareText)
        .map((containerId) => [containerId, this.observeContainer(containerId, activeContainers)]),
    );
  }

  anchorResolution(): Record<string, unknown>[] {
    const selectedSequence = new Set(
      [...this.sequenceWinners("setup:1:6").values()].map(({ operation }) => operation),
    );
    const selectedTree = this.selectedTree("setup:1:10");
    return this.roots.anchors.map((anchor) => {
      if (anchor.kind === "sequence") {
        const fact = this.sequencePlacements.find(({ operation }) => operation === anchor.token);
        return {
          id: anchor.id,
          kind: anchor.kind,
          token: anchor.token,
          available: fact !== undefined,
          active: selectedSequence.has(anchor.token),
        };
      }
      if (anchor.kind === "text") {
        const fact = this.textScalars.find(({ scalarId }) => scalarId === anchor.token);
        const retracted = this.visibleTextRetractions("setup:1:2").has(anchor.token);
        return {
          id: anchor.id,
          kind: anchor.kind,
          token: anchor.token,
          available: fact !== undefined,
          retracted,
        };
      }
      const fact = this.treePlacements.find(({ operation }) => operation === anchor.token);
      return {
        id: anchor.id,
        kind: anchor.kind,
        token: anchor.token,
        available: fact !== undefined,
        active: [...selectedTree.values()].some(({ operation }) => operation === anchor.token),
      };
    });
  }

  coverage(): { set: string[][]; map: string[][] } {
    return {
      set: this.setRetracts.map(({ covers }) => [...covers]),
      map: this.mapRetracts.map(({ covers }) => [...covers]),
    };
  }

  currentContext(): CausalContext {
    return clone(this.causalContexts.get(this.checkpoint().currentContextRoot)!);
  }

  classifyDependency(
    contextRoot: string,
    groupId: string,
  ): "included" | "dependencyRejected" | "missingDependency" | "dependencyExcluded" {
    const settlement = this.settled.get(groupId);
    if (settlement === undefined || settlement.lineage !== this.lineage) return "missingDependency";
    if (settlement.outcome === "rejected") return "dependencyRejected";
    return this.membersOf(contextRoot).has(groupId) ? "included" : "dependencyExcluded";
  }

  deliverPush(groups: readonly Group[]): Delivery {
    const staged = new FactState(this.checkpoint(), this.revisionFrontiers);
    const before = staged.coverageEdgeCount();
    for (const group of groups) {
      const result = staged.deliver(group);
      if (result.status !== "applied") return result;
      if (staged.coverageEdgeCount() - before > 16_384) {
        return { status: "rejected", code: "limitExceeded" };
      }
    }
    this.replace(staged);
    return { status: "applied" };
  }

  private coverageEdgeCount(): number {
    return [...this.setRetracts, ...this.mapRetracts].reduce(
      (total, fact) => total + fact.covers.length,
      0,
    );
  }

  private contextForMembers(ids: Iterable<string>, epoch: string): CausalContext {
    const settlements = [...ids]
      .map((id) => this.settled.get(id))
      .filter((item): item is Settlement => item?.outcome === "applied");
    const context = deriveCausalContext(this.lineage, epoch, settlements);
    this.causalContexts.set(context.root, context);
    return context;
  }

  private membersOf(contextRoot: string): Set<string> {
    const context = this.causalContexts.get(contextRoot);
    if (context === undefined || context.lineage !== this.lineage) {
      throw new Error(`unknown or foreign context ${contextRoot}`);
    }
    const result = new Set<string>();
    for (const settlement of this.settled.values()) {
      if (settlement.lineage !== this.lineage || settlement.outcome !== "applied") continue;
      const through = contextCounter(context, settlement.actorId);
      const counter = settlement.id.slice(settlement.id.lastIndexOf(":") + 1);
      if (through !== undefined && BigInt(counter) <= BigInt(through)) result.add(settlement.id);
    }
    return result;
  }

  private semanticSnapshotRoot(contextRoot: string): string {
    const members = this.membersOf(contextRoot);
    const contributed = (facts: readonly { contributor: string }[]) =>
      sorted(facts.filter((fact) => members.has(fact.contributor)));
    return normalizedDigest({
      contextRoot,
      containers: contributed(this.containers),
      values: contributed(this.values),
      counts: contributed(this.counts),
      setAdds: contributed(this.setAdds),
      setRetracts: contributed(this.setRetracts),
      mapAssignments: contributed(this.mapAssignments),
      mapRetracts: contributed(this.mapRetracts),
      sequenceValues: contributed(this.sequenceValues),
      sequencePlacements: contributed(this.sequencePlacements),
      textScalars: contributed(this.textScalars),
      treeNodes: contributed(this.treeNodes),
      treePlacements: contributed(this.treePlacements),
    });
  }

  private actorAdmission(group: Group): string | null {
    const host = this.contextForMembers(
      [...this.settled.values()]
        .filter(
          (settlement) =>
            settlement.outcome === "applied" &&
            (settlement.epoch === this.epoch || this.originGroups.has(settlement.id)),
        )
        .map(({ id }) => id),
      this.epoch,
    );
    const author = this.contextForMembers(this.causalClosure(group.dependencyGroupIds), this.epoch);
    const hostThrough = contextCounter(host, group.actorId);
    const authorThrough = contextCounter(author, group.actorId);
    if (hostThrough !== undefined && BigInt(group.counter) <= BigInt(hostThrough)) {
      return "actorGapSealed";
    }
    if (authorThrough !== hostThrough) return "actorChainFork";
    return null;
  }

  private replace(staged: FactState): void {
    Object.assign(this, staged);
  }

  private dependencyAvailable(id: string): boolean {
    const settlement = this.settled.get(id);
    return (
      settlement?.outcome === "applied" &&
      (settlement.epoch === this.epoch || this.originGroups.has(id))
    );
  }

  private makeSettlement(
    group: Group,
    fingerprint: string,
    outcome: "applied" | "rejected",
    code?: RejectionCode,
  ): Settlement {
    const height = heightAfterDependencies(
      group.dependencyGroupIds.map((dependency) => this.settled.get(dependency)?.height),
    );
    return {
      id: group.id,
      lineage: this.lineage,
      actorId: group.actorId,
      fingerprint,
      epoch: group.epoch,
      contextRoot: this.contextForMembers(this.causalClosure(group.dependencyGroupIds), group.epoch)
        .root,
      height,
      kind: group.operations.every(({ type }) => type === "groupVisibilityAssign")
        ? "visibility"
        : "ordinary",
      outcome,
      ...(code === undefined ? {} : { code }),
    };
  }

  private causalClosure(frontier: readonly string[]): Set<string> {
    const result = new Set<string>();
    const visit = (id: string): void => {
      if (result.has(id)) return;
      const settlement = this.settled.get(id);
      if (settlement?.outcome !== "applied") throw new Error(`causal group ${id} is absent`);
      result.add(id);
      for (const dependency of this.membersOf(settlement.contextRoot)) visit(dependency);
    };
    for (const id of frontier) visit(id);
    return result;
  }

  private apply(group: Group): void {
    validateFutureGroupShape(group);
    const height = heightAfterDependencies(
      group.dependencyGroupIds.map((dependency) => this.settled.get(dependency)?.height),
    );
    const causal = this.causalClosure(group.dependencyGroupIds);
    const coverageBefore = this.coverageEdgeCount();
    const visibilityOnly = group.operations.every(({ type }) => type === "groupVisibilityAssign");
    if (visibilityOnly !== group.operations.some(({ type }) => type === "groupVisibilityAssign")) {
      throw new Error("mixed visibility group");
    }
    for (const operation of group.operations) {
      const ordinal = groupOrdinal(operation);
      const priority = { height, actorId: group.actorId, counter: group.counter, ordinal };
      this.applyOperation(group, operation, priority, causal);
    }
    if (this.coverageEdgeCount() - coverageBefore > 8_192) {
      throw new CoverageLimitExceeded("group implicit coverage exceeds 8192");
    }
    for (const containerId of this.containers.filter(
      ({ contributor }) => contributor === group.id,
    )) {
      const owner = this.mapAssignments.find(
        ({ operation }) => operation === containerId.ownerOperation,
      );
      if (
        owner?.value.type !== "container" ||
        owner.value.containerId !== containerId.operation ||
        owner.value.kind !== containerId.kind
      ) {
        throw new Error(`dynamic containerId ${containerId.operation} has no exact map owner link`);
      }
    }
  }

  private applyOperation(
    group: Group,
    operation: Operation,
    priority: Priority,
    causal: Set<string>,
  ): void {
    const contributor = group.id;
    switch (operation.type) {
      case "containerCreate": {
        if (operation.owner.path.length !== 0) throw new Error("research owner path must be empty");
        if (
          !group.operations.some(({ id }) => id === operation.owner.operationId) &&
          !this.operationIsCausal(operation.owner.operationId, causal)
        ) {
          throw new Error(`owner operation ${operation.owner.operationId} is not causal`);
        }
        if (this.containers.some(({ operation: id }) => id === operation.id)) {
          throw new Error(`duplicate containerId ${operation.id}`);
        }
        this.containers.push({
          contributor,
          operation: operation.id,
          kind: operation.kind,
          ownerOperation: operation.owner.operationId,
        });
        return;
      }
      case "registerAssign":
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        this.values.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          value: clone(operation.value),
        });
        return;
      case "countAdd":
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        BigInt(operation.delta);
        this.counts.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          delta: operation.delta,
        });
        return;
      case "setAdd":
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        this.setAdds.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          value: clone(operation.value),
        });
        return;
      case "setRetract": {
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        const retracted = this.retractedAtCut(this.setRetracts, causal, group.id, priority.ordinal);
        const covers = this.setAdds
          .filter(
            (fact) =>
              fact.containerId === operation.containerId &&
              canonicalValue(fact.value) === canonicalValue(operation.value) &&
              (causal.has(fact.contributor) ||
                (fact.contributor === group.id &&
                  groupOrdinalFromId(fact.operation) < priority.ordinal)) &&
              this.visibleAtCut(fact.contributor, causal) &&
              !retracted.has(fact.operation),
          )
          .map(({ operation: id }) => id)
          .sort(compareText);
        if (covers.length > 4_096) {
          throw new CoverageLimitExceeded("operation implicit coverage exceeds 4096");
        }
        this.setRetracts.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          subject: canonicalValue(operation.value),
          covers,
        });
        return;
      }
      case "mapAssign":
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        this.mapAssignments.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          key: operation.key,
          value: clone(operation.value),
        });
        return;
      case "mapRetract": {
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        const retracted = this.retractedAtCut(this.mapRetracts, causal, group.id, priority.ordinal);
        const covers = this.mapAssignments
          .filter(
            (fact) =>
              fact.containerId === operation.containerId &&
              fact.key === operation.key &&
              (causal.has(fact.contributor) ||
                (fact.contributor === group.id &&
                  groupOrdinalFromId(fact.operation) < priority.ordinal)) &&
              this.visibleAtCut(fact.contributor, causal) &&
              !retracted.has(fact.operation),
          )
          .map(({ operation: id }) => id)
          .sort(compareText);
        if (covers.length > 4_096) {
          throw new CoverageLimitExceeded("operation implicit coverage exceeds 4096");
        }
        this.mapRetracts.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          subject: operation.key,
          covers,
        });
        return;
      }
      case "sequenceInsert":
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        if (operation.afterPositionId !== null)
          this.requireSequencePlacement(
            operation.afterPositionId,
            operation.containerId,
            causal,
            group.id,
            priority.ordinal,
          );
        if (operation.elementId !== operation.id)
          throw new Error("sequence insert identity mismatch");
        this.sequenceValues.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          elementId: operation.elementId,
          value: clone(operation.value),
        });
        this.sequencePlacements.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          elementId: operation.elementId,
          afterPositionId: operation.afterPositionId,
        });
        return;
      case "sequenceMove":
        this.requireSequenceElement(
          operation.elementId,
          operation.containerId,
          causal,
          group.id,
          priority.ordinal,
        );
        if (operation.afterPositionId !== null)
          this.requireSequencePlacement(
            operation.afterPositionId,
            operation.containerId,
            causal,
            group.id,
            priority.ordinal,
          );
        this.sequencePlacements.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          elementId: operation.elementId,
          afterPositionId: operation.afterPositionId,
        });
        return;
      case "sequenceRetract":
        this.requireSequenceElement(
          operation.elementId,
          operation.containerId,
          causal,
          group.id,
          priority.ordinal,
        );
        this.sequenceRetracts.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          elementId: operation.elementId,
        });
        return;
      case "textInsert": {
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        if (operation.afterScalarId !== null)
          this.requireScalar(
            operation.afterScalarId,
            operation.containerId,
            causal,
            group.id,
            priority.ordinal,
          );
        let after = operation.afterScalarId;
        for (const [offset, value] of Array.from(operation.text).entries()) {
          const scalarId = `${operation.id}/${offset}`;
          this.textScalars.push({
            contributor,
            priority,
            operation: operation.id,
            containerId: operation.containerId,
            scalarId,
            afterScalarId: after,
            value,
          });
          after = scalarId;
        }
        return;
      }
      case "textRetract":
        for (const scalar of operation.scalarIds)
          this.requireScalar(scalar, operation.containerId, causal, group.id, priority.ordinal);
        this.textRetracts.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          scalarIds: [...operation.scalarIds].sort(compareText),
        });
        return;
      case "textMarkAssign":
      case "textMarkRetract":
        for (const scalar of operation.scalarIds)
          this.requireScalar(scalar, operation.containerId, causal, group.id, priority.ordinal);
        if (operation.affinity === undefined) {
          throw new Error("text mark affinity is required");
        }
        const visible = this.textAtCut(operation.containerId, causal, group.id, priority.ordinal);
        const first = visible.findIndex(({ scalarId }) => scalarId === operation.scalarIds[0]);
        const last = visible.findIndex(
          ({ scalarId }) => scalarId === operation.scalarIds[operation.scalarIds.length - 1],
        );
        if (first < 0 || last < first) throw new Error("text mark range is not contiguous");
        if (
          visible
            .slice(first, last + 1)
            .some(({ scalarId }, index) => scalarId !== operation.scalarIds[index]) ||
          last - first + 1 !== operation.scalarIds.length
        ) {
          throw new Error("text mark range is not contiguous");
        }
        const startAnchor: TextBoundary =
          operation.affinity.start === "fixed"
            ? { side: "right", scalarId: visible[first]!.scalarId }
            : first === 0
              ? { side: "start" }
              : { side: "left", scalarId: visible[first - 1]!.scalarId };
        const endAnchor: TextBoundary =
          operation.affinity.end === "fixed"
            ? { side: "left", scalarId: visible[last]!.scalarId }
            : last + 1 === visible.length
              ? { side: "end" }
              : { side: "right", scalarId: visible[last + 1]!.scalarId };
        this.textMarks.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          scalarIds: [...operation.scalarIds].sort(compareText),
          key: operation.key,
          value: operation.type === "textMarkAssign" ? clone(operation.value) : null,
          affinity: clone(operation.affinity),
          startAnchor,
          endAnchor,
        });
        return;
      case "treeInsert":
        this.requireContainer(operation.containerId, causal, group.id, priority.ordinal);
        if (operation.nodeId !== operation.id) throw new Error("tree insert identity mismatch");
        if (operation.parentNodeId !== null)
          this.requireTreeNode(
            operation.parentNodeId,
            operation.containerId,
            causal,
            group.id,
            priority.ordinal,
          );
        if (operation.afterPositionId !== null)
          this.requireTreePlacement(
            operation.afterPositionId,
            operation.containerId,
            operation.parentNodeId,
            causal,
            group.id,
            priority.ordinal,
          );
        this.treeNodes.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          nodeId: operation.nodeId,
          value: clone(operation.value),
        });
        this.treePlacements.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          nodeId: operation.nodeId,
          parentNodeId: operation.parentNodeId,
          afterPositionId: operation.afterPositionId,
        });
        return;
      case "treeMove":
        this.requireTreeNode(
          operation.nodeId,
          operation.containerId,
          causal,
          group.id,
          priority.ordinal,
        );
        if (operation.parentNodeId !== null)
          this.requireTreeNode(
            operation.parentNodeId,
            operation.containerId,
            causal,
            group.id,
            priority.ordinal,
          );
        if (operation.afterPositionId !== null)
          this.requireTreePlacement(
            operation.afterPositionId,
            operation.containerId,
            operation.parentNodeId,
            causal,
            group.id,
            priority.ordinal,
          );
        this.treePlacements.push({
          contributor,
          priority,
          operation: operation.id,
          containerId: operation.containerId,
          nodeId: operation.nodeId,
          parentNodeId: operation.parentNodeId,
          afterPositionId: operation.afterPositionId,
        });
        return;
      case "treeRetract":
        this.requireTreeNode(
          operation.nodeId,
          operation.containerId,
          causal,
          group.id,
          priority.ordinal,
        );
        this.treeRetracts.push({
          contributor,
          operation: operation.id,
          containerId: operation.containerId,
          nodeId: operation.nodeId,
        });
        return;
      case "groupVisibilityAssign": {
        const groupId = this.settled.get(operation.groupId);
        if (groupId?.outcome !== "applied" || !causal.has(operation.groupId))
          throw new Error("visibility groupId is not causally prior");
        if (groupId.actorId !== group.actorId)
          throw new Error("visibility groupId actorId differs");
        if (groupId.kind !== "ordinary") throw new Error("visibility groupId is not ordinary");
        this.visibility.push({
          contributor,
          priority,
          operation: operation.id,
          groupId: operation.groupId,
          visible: operation.visible,
        });
      }
    }
  }

  private requireOperation(
    id: string,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    const contributor = this.operationContributor(id);
    if (
      contributor === undefined ||
      !(causal.has(contributor) || (contributor === current && groupOrdinalFromId(id) < ordinal))
    ) {
      throw new Error(`operation ${id} is not causal`);
    }
  }

  private operationIsCausal(id: string, causal: ReadonlySet<string>): boolean {
    const contributor = this.operationContributor(id);
    return contributor !== undefined && causal.has(contributor);
  }

  private requireContainer(
    id: string,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    if (this.rootContainers.has(id)) return;
    this.requireOperation(id, causal, current, ordinal);
  }

  private requireSequencePlacement(
    id: string,
    containerId: string,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    const fact = this.sequencePlacements.find(
      ({ operation, containerId: factContainer }) =>
        operation === id && factContainer === containerId,
    );
    if (
      fact === undefined ||
      !(
        causal.has(fact.contributor) ||
        (fact.contributor === current && groupOrdinalFromId(id) < ordinal)
      )
    )
      throw new Error(`sequence placement ${id} is not causal`);
  }

  private requireSequenceElement(
    id: string,
    containerId: string,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    const fact = this.sequenceValues.find(
      ({ elementId, containerId: factContainer }) =>
        elementId === id && factContainer === containerId,
    );
    if (
      fact === undefined ||
      !(
        causal.has(fact.contributor) ||
        (fact.contributor === current && groupOrdinalFromId(fact.operation) < ordinal)
      )
    )
      throw new Error(`sequence elementId ${id} is not causal`);
  }

  private requireScalar(
    id: string,
    containerId: string,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    const fact = this.textScalars.find(
      ({ scalarId, containerId: factContainer }) =>
        scalarId === id && factContainer === containerId,
    );
    if (
      fact === undefined ||
      !(
        causal.has(fact.contributor) ||
        (fact.contributor === current && groupOrdinalFromId(fact.operation) < ordinal)
      )
    )
      throw new Error(`text scalar ${id} is not causal`);
  }

  private requireTreeNode(
    id: string,
    containerId: string,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    const fact = this.treeNodes.find(
      ({ nodeId, containerId: factContainer }) => nodeId === id && factContainer === containerId,
    );
    if (
      fact === undefined ||
      !(
        causal.has(fact.contributor) ||
        (fact.contributor === current && groupOrdinalFromId(fact.operation) < ordinal)
      )
    )
      throw new Error(`tree nodeId ${id} is not causal`);
  }

  private requireTreePlacement(
    id: string,
    containerId: string,
    parentNodeId: string | null,
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): void {
    const fact = this.treePlacements.find(
      ({ operation, containerId: factContainer, parentNodeId: factParent }) =>
        operation === id && factContainer === containerId && factParent === parentNodeId,
    );
    if (
      fact === undefined ||
      !(
        causal.has(fact.contributor) ||
        (fact.contributor === current && groupOrdinalFromId(fact.operation) < ordinal)
      )
    )
      throw new Error(`tree placement ${id} is not causal`);
  }

  private operationContributor(id: string): string | undefined {
    const families: { operation: string; contributor: string }[][] = [
      this.containers,
      this.values,
      this.counts,
      this.setAdds,
      this.setRetracts,
      this.mapAssignments,
      this.mapRetracts,
      this.sequenceValues,
      this.sequencePlacements,
      this.sequenceRetracts,
      this.textScalars,
      this.textRetracts,
      this.textMarks,
      this.treeNodes,
      this.treePlacements,
      this.treeRetracts,
      this.visibility,
    ];
    for (const family of families) {
      const fact = family.find(({ operation }) => operation === id);
      if (fact !== undefined) return fact.contributor;
    }
    return undefined;
  }

  private retractedAtCut(
    facts: readonly RetractionFact[],
    causal: Set<string>,
    current: string,
    ordinal: number,
  ): Set<string> {
    return new Set(
      facts
        .filter(
          ({ contributor, operation }) =>
            (causal.has(contributor) ||
              (contributor === current && groupOrdinalFromId(operation) < ordinal)) &&
            this.visibleAtCut(contributor, causal),
        )
        .flatMap(({ covers }) => covers),
    );
  }

  private textAtCut(
    containerId: string,
    causal: ReadonlySet<string>,
    current: string,
    ordinal: number,
  ): ScalarFact[] {
    const known = this.textScalars.filter(
      (fact) =>
        fact.containerId === containerId &&
        (causal.has(fact.contributor) ||
          (fact.contributor === current && groupOrdinalFromId(fact.operation) < ordinal)),
    );
    const children = new Map<string | null, ScalarFact[]>();
    for (const fact of known) {
      const bucket = children.get(fact.afterScalarId) ?? [];
      bucket.push(fact);
      children.set(fact.afterScalarId, bucket);
    }
    for (const bucket of children.values())
      bucket.sort((left, right) => comparePriority(right.priority, left.priority));
    const ordered: ScalarFact[] = [];
    const visit = (anchor: string | null): void => {
      for (const fact of children.get(anchor) ?? []) {
        ordered.push(fact);
        visit(fact.scalarId);
      }
    };
    visit(null);
    const retracted = new Set(
      this.textRetracts
        .filter(
          (fact) =>
            fact.containerId === containerId &&
            (causal.has(fact.contributor) ||
              (fact.contributor === current && groupOrdinalFromId(fact.operation) < ordinal)) &&
            this.visibleAtCut(fact.contributor, causal),
        )
        .flatMap(({ scalarIds }) => scalarIds),
    );
    return ordered.filter(
      (fact) => this.visibleAtCut(fact.contributor, causal) && !retracted.has(fact.scalarId),
    );
  }

  private visibleAtCut(contributor: string, cut?: ReadonlySet<string>): boolean {
    const controls = this.visibility.filter(
      (fact) =>
        fact.groupId === contributor &&
        this.contributorActive(fact.contributor) &&
        (cut === undefined || cut.has(fact.contributor)),
    );
    return (
      controls.reduce<VisibilityFact | undefined>(
        (winner, fact) =>
          winner === undefined || comparePriority(winner.priority, fact.priority) < 0
            ? fact
            : winner,
        undefined,
      )?.visible ?? true
    );
  }

  private contributorActive(id: string): boolean {
    const settlement = this.settled.get(id);
    return (
      settlement?.outcome === "applied" &&
      (settlement.epoch === this.epoch || this.originGroups.has(id))
    );
  }

  private visibleFacts<T extends { contributor: string }>(facts: readonly T[]): T[] {
    return facts.filter(
      ({ contributor }) => this.contributorActive(contributor) && this.visibleAtCut(contributor),
    );
  }

  private activeContainers(): Set<string> {
    const active = new Set(this.rootContainers.keys());
    let changed = true;
    while (changed) {
      changed = false;
      for (const containerId of this.containers) {
        if (active.has(containerId.operation)) continue;
        const owner = this.mapAssignments.find(
          ({ operation }) => operation === containerId.ownerOperation,
        );
        if (
          owner !== undefined &&
          active.has(owner.containerId) &&
          this.mapWinners(owner.containerId).get(owner.key)?.operation === owner.operation
        ) {
          active.add(containerId.operation);
          changed = true;
        }
      }
    }
    return active;
  }

  private observeContainer(containerId: string, active: ReadonlySet<string>): unknown {
    const kind =
      this.rootContainers.get(containerId) ??
      this.containers.find(({ operation }) => operation === containerId)?.kind;
    if (kind === undefined) throw new Error(`unknown active containerId ${containerId}`);
    switch (kind) {
      case "register": {
        const winner = maximum(
          this.visibleFacts(this.values).filter((fact) => fact.containerId === containerId),
          (fact) => fact.priority,
        );
        return winner === undefined
          ? { kind, assigned: false }
          : { kind, assigned: true, value: winner.value };
      }
      case "count": {
        const value = this.visibleFacts(this.counts)
          .filter((fact) => fact.containerId === containerId)
          .reduce((sum, fact) => sum + BigInt(fact.delta), 0n);
        return { kind, value: value.toString() };
      }
      case "set": {
        const retracted = new Set(
          this.visibleFacts(this.setRetracts)
            .filter((fact) => fact.containerId === containerId)
            .flatMap(({ covers }) => covers),
        );
        const values = new Map<string, CanonicalValue>();
        for (const fact of this.visibleFacts(this.setAdds))
          if (fact.containerId === containerId && !retracted.has(fact.operation))
            values.set(canonicalValue(fact.value), fact.value);
        return {
          kind,
          values: [...values].sort(([a], [b]) => compareText(a, b)).map(([, value]) => value),
        };
      }
      case "map": {
        const entries = [...this.mapWinners(containerId)]
          .filter(([, fact]) => valueReferencesActive(fact.value, active))
          .sort(([a], [b]) => compareText(a, b))
          .map(([key, fact]) => ({ key, value: fact.value }));
        return { kind, entries };
      }
      case "sequence":
        return this.observeSequence(containerId);
      case "text":
        return this.observeText(containerId);
      case "tree":
        return this.observeTree(containerId);
    }
  }

  private mapWinners(containerId: string): Map<string, MapAssignFact> {
    const retracted = new Set(
      this.visibleFacts(this.mapRetracts)
        .filter((fact) => fact.containerId === containerId)
        .flatMap(({ covers }) => covers),
    );
    const winners = new Map<string, MapAssignFact>();
    for (const fact of this.visibleFacts(this.mapAssignments)) {
      if (fact.containerId !== containerId || retracted.has(fact.operation)) continue;
      const prior = winners.get(fact.key);
      if (prior === undefined || comparePriority(prior.priority, fact.priority) < 0)
        winners.set(fact.key, fact);
    }
    return winners;
  }

  private sequenceWinners(containerId: string): Map<string, SequencePlacementFact> {
    const winners = new Map<string, SequencePlacementFact>();
    for (const fact of this.visibleFacts(this.sequencePlacements)) {
      if (fact.containerId !== containerId) continue;
      const prior = winners.get(fact.elementId);
      if (prior === undefined || comparePriority(prior.priority, fact.priority) < 0)
        winners.set(fact.elementId, fact);
    }
    return winners;
  }

  private observeSequence(containerId: string): unknown {
    const values = new Map(
      this.visibleFacts(this.sequenceValues)
        .filter((fact) => fact.containerId === containerId)
        .map((fact) => [fact.elementId, fact.value]),
    );
    const retracted = new Set(
      this.visibleFacts(this.sequenceRetracts)
        .filter((fact) => fact.containerId === containerId)
        .map(({ elementId }) => elementId),
    );
    const winners = this.sequenceWinners(containerId);
    const children = new Map<string | null, SequencePlacementFact[]>();
    for (const fact of this.visibleFacts(this.sequencePlacements).filter(
      (item) => item.containerId === containerId,
    )) {
      const bucket = children.get(fact.afterPositionId) ?? [];
      bucket.push(fact);
      children.set(fact.afterPositionId, bucket);
    }
    for (const bucket of children.values())
      bucket.sort((a, b) => comparePriority(b.priority, a.priority));
    const ordered: string[] = [];
    const visit = (anchor: string | null): void => {
      for (const fact of children.get(anchor) ?? []) {
        if (
          values.has(fact.elementId) &&
          winners.get(fact.elementId)?.operation === fact.operation &&
          !retracted.has(fact.elementId)
        )
          ordered.push(fact.elementId);
        visit(fact.operation);
      }
    };
    visit(null);
    return { kind: "sequence", elements: ordered.map((id) => ({ id, value: values.get(id) })) };
  }

  private visibleTextRetractions(containerId: string): Set<string> {
    return new Set(
      this.visibleFacts(this.textRetracts)
        .filter((fact) => fact.containerId === containerId)
        .flatMap(({ scalarIds }) => scalarIds),
    );
  }

  private textMarkCovers(
    mark: MarkFact,
    scalar: ScalarFact,
    topology: readonly ScalarFact[],
  ): boolean {
    if (mark.scalarIds.includes(scalar.scalarId)) return true;
    const settlement = this.settled.get(mark.contributor);
    if (settlement === undefined) throw new Error(`missing mark settlement ${mark.contributor}`);
    const known =
      this.membersOf(settlement.contextRoot).has(scalar.contributor) ||
      (scalar.contributor === mark.contributor &&
        groupOrdinalFromId(scalar.operation) < groupOrdinalFromId(mark.operation));
    if (known) return false;
    const boundaryIndex = (boundary: TextBoundary): number => {
      if (boundary.side === "start") return 0;
      if (boundary.side === "end") return topology.length;
      const anchor = boundary.scalarId;
      const index = topology.findIndex(({ scalarId }) => scalarId === anchor);
      if (index < 0) throw new Error(`missing text mark anchor ${anchor}`);
      return boundary.side === "left" ? index + 1 : index;
    };
    const scalarIndex = topology.findIndex(({ scalarId }) => scalarId === scalar.scalarId);
    return (
      scalarIndex >= boundaryIndex(mark.startAnchor) && scalarIndex < boundaryIndex(mark.endAnchor)
    );
  }

  private observeText(containerId: string): unknown {
    const retracted = this.visibleTextRetractions(containerId);
    const children = new Map<string | null, ScalarFact[]>();
    for (const fact of this.textScalars.filter(
      (item) => item.containerId === containerId && this.contributorActive(item.contributor),
    )) {
      const bucket = children.get(fact.afterScalarId) ?? [];
      bucket.push(fact);
      children.set(fact.afterScalarId, bucket);
    }
    for (const bucket of children.values())
      bucket.sort((a, b) => comparePriority(b.priority, a.priority));
    const topology: ScalarFact[] = [];
    const visit = (anchor: string | null): void => {
      for (const fact of children.get(anchor) ?? []) {
        topology.push(fact);
        visit(fact.scalarId);
      }
    };
    visit(null);
    const visible = topology.filter(
      (fact) => this.visibleAtCut(fact.contributor) && !retracted.has(fact.scalarId),
    );
    const marks: { item: string; key: string; value: CanonicalValue }[] = [];
    for (const scalar of visible) {
      const keys = new Set(
        this.visibleFacts(this.textMarks)
          .filter(
            (fact) =>
              fact.containerId === containerId && this.textMarkCovers(fact, scalar, topology),
          )
          .map(({ key }) => key),
      );
      for (const key of [...keys].sort(compareText)) {
        const winner = maximum(
          this.visibleFacts(this.textMarks).filter(
            (fact) =>
              fact.containerId === containerId &&
              fact.key === key &&
              this.textMarkCovers(fact, scalar, topology),
          ),
          (fact) => fact.priority,
        );
        if (winner?.value !== null && winner?.value !== undefined)
          marks.push({ item: scalar.scalarId, key, value: winner.value });
      }
    }
    return {
      kind: "text",
      text: visible.map(({ value }) => value).join(""),
      scalars: visible.map(({ scalarId }) => scalarId),
      marks,
    };
  }

  private selectedTree(containerId: string): Map<string, TreePlacementFact> {
    const visibleNodes = new Set(
      this.visibleFacts(this.treeNodes)
        .filter((fact) => fact.containerId === containerId)
        .map(({ nodeId }) => nodeId),
    );
    const candidates = new Map<string, TreePlacementFact[]>();
    for (const fact of this.visibleFacts(this.treePlacements).filter(
      (item) => item.containerId === containerId && visibleNodes.has(item.nodeId),
    )) {
      const bucket = candidates.get(fact.nodeId) ?? [];
      bucket.push(fact);
      candidates.set(fact.nodeId, bucket);
    }
    for (const bucket of candidates.values())
      bucket.sort((a, b) => comparePriority(b.priority, a.priority));
    const indexes = new Map([...candidates.keys()].map((nodeId) => [nodeId, 0]));
    const selected = (nodeId: string): TreePlacementFact | undefined =>
      candidates.get(nodeId)?.[indexes.get(nodeId) ?? 0];
    while (true) {
      let cycle: string[] | undefined;
      for (const start of candidates.keys()) {
        const path: string[] = [];
        const positions = new Map<string, number>();
        let cursor: string | null = start;
        while (cursor !== null && candidates.has(cursor)) {
          const position = positions.get(cursor);
          if (position !== undefined) {
            cycle = path.slice(position);
            break;
          }
          positions.set(cursor, path.length);
          path.push(cursor);
          cursor = selected(cursor)?.parentNodeId ?? null;
        }
        if (cycle !== undefined) break;
      }
      if (cycle === undefined) break;
      const loser = cycle
        .map((nodeId) => ({ nodeId, placement: selected(nodeId)! }))
        .reduce((left, right) =>
          comparePriority(left.placement.priority, right.placement.priority) <= 0 ? left : right,
        );
      indexes.set(loser.nodeId, (indexes.get(loser.nodeId) ?? 0) + 1);
    }
    return new Map(
      [...candidates.keys()].flatMap((nodeId) => {
        const placement = selected(nodeId);
        return placement === undefined ? [] : [[nodeId, placement] as const];
      }),
    );
  }

  private observeTree(containerId: string): unknown {
    const values = new Map(
      this.visibleFacts(this.treeNodes)
        .filter((fact) => fact.containerId === containerId)
        .map((fact) => [fact.nodeId, fact.value]),
    );
    const retracted = new Set(
      this.visibleFacts(this.treeRetracts)
        .filter((fact) => fact.containerId === containerId)
        .map(({ nodeId }) => nodeId),
    );
    const selected = this.selectedTree(containerId);
    const byGap = new Map<string, TreePlacementFact[]>();
    const gapKey = (parentNodeId: string | null, after: string | null): string =>
      `${parentNodeId ?? ""}\u0000${after ?? ""}`;
    for (const fact of this.visibleFacts(this.treePlacements).filter(
      (item) => item.containerId === containerId,
    )) {
      const key = gapKey(fact.parentNodeId, fact.afterPositionId);
      const bucket = byGap.get(key) ?? [];
      bucket.push(fact);
      byGap.set(key, bucket);
    }
    for (const bucket of byGap.values())
      bucket.sort((a, b) => comparePriority(b.priority, a.priority));
    const order = (parentNodeId: string | null): string[] => {
      const result: string[] = [];
      const visit = (after: string | null): void => {
        for (const fact of byGap.get(gapKey(parentNodeId, after)) ?? []) {
          if (
            selected.get(fact.nodeId)?.operation === fact.operation &&
            !retracted.has(fact.nodeId)
          )
            result.push(fact.nodeId);
          visit(fact.operation);
        }
      };
      visit(null);
      return result;
    };
    const nodeId = (id: string): unknown => ({
      id,
      value: values.get(id),
      children: order(id).map(nodeId),
    });
    return { kind: "tree", roots: order(null).map(nodeId) };
  }
}

function groupOrdinalFromId(id: string): number {
  return Number(id.slice(id.lastIndexOf(":") + 1));
}

function maximum<T>(items: readonly T[], priority: (item: T) => Priority): T | undefined {
  return items.reduce<T | undefined>(
    (winner, item) =>
      winner === undefined || comparePriority(priority(winner), priority(item)) < 0 ? item : winner,
    undefined,
  );
}

function valueReferencesActive(value: CanonicalValue, active: ReadonlySet<string>): boolean {
  switch (value.type) {
    case "container":
      return active.has(value.containerId);
    case "array":
      return value.items.every((item) => valueReferencesActive(item, active));
    case "object":
      return value.entries.every(({ value: item }) => valueReferencesActive(item, active));
    default:
      return true;
  }
}

export class NormalizedSubject {
  #state: FactState;

  private constructor(state: FactState) {
    this.#state = state;
  }

  static empty(scenario: Scenario, roots: ResearchRoots, lineage: string): NormalizedSubject {
    return new NormalizedSubject(FactState.empty(scenario, roots, lineage));
  }

  static reopen(checkpoint: NormalizedCheckpoint): NormalizedSubject {
    return new NormalizedSubject(new FactState(clone(checkpoint)));
  }

  deliver(group: Group): Delivery {
    return this.#state.deliver(clone(group));
  }

  restore(revision: string, nextEpoch: string): void {
    const staged = new FactState(this.#state.checkpoint());
    staged.restore(revision, nextEpoch);
    this.#state = staged;
  }

  checkpoint(): NormalizedCheckpoint {
    return this.#state.checkpoint();
  }

  observe(): Record<string, unknown> {
    return this.#state.observe();
  }

  anchorResolution(): Record<string, unknown>[] {
    return this.#state.anchorResolution();
  }

  coverage(): { set: string[][]; map: string[][] } {
    return this.#state.coverage();
  }

  currentContext(): CausalContext {
    return this.#state.currentContext();
  }

  hasContext(root: string): boolean {
    return this.#state.checkpoint().causalContexts.some((context) => context.root === root);
  }

  classifyDependency(
    contextRoot: string,
    groupId: string,
  ): "included" | "dependencyRejected" | "missingDependency" | "dependencyExcluded" {
    return this.#state.classifyDependency(contextRoot, groupId);
  }

  deliverPush(groups: readonly Group[]): Delivery {
    return this.#state.deliverPush(groups.map(clone));
  }
}

export class VisibleJsonSnapshotMutant {
  readonly #value: Record<string, unknown>;

  constructor(value: Record<string, unknown>) {
    this.#value = clone(value);
  }

  deliver(group: Group): Delivery {
    validateFutureGroupShape(group);
    return { status: "applied" };
  }

  observe(): Record<string, unknown> {
    return clone(this.#value);
  }
}

export class SourceLookupMutant {
  readonly #sourceBodies = new Map<string, Group>();

  constructor(_checkpoint: NormalizedCheckpoint) {}

  deliver(group: Group): Delivery {
    const dependency = group.dependencyGroupIds.find((id) => !this.#sourceBodies.has(id));
    if (dependency !== undefined) throw new Error(`covered source body ${dependency} is absent`);
    return { status: "applied" };
  }
}

export function findGroup(fixture: ResearchFixture, id: string): Group {
  const group = fixture.scenario.groups.find((candidate) => candidate.id === id);
  if (group === undefined) throw new Error(`unknown research group ${id}`);
  return clone(group);
}

export function prefixOracle(
  fixture: ResearchFixture,
  delivery = fixture.prefixDeliveries[0]!,
): SourceBodyOracle {
  const oracle = new SourceBodyOracle(fixture.scenario, fixture.roots);
  for (const id of delivery) {
    const outcome = oracle.deliver(findGroup(fixture, id));
    if (outcome.status !== "applied")
      throw new Error(`oracle prefix ${id} failed: ${JSON.stringify(outcome)}`);
  }
  return oracle;
}

export function prefixNormalized(
  fixture: ResearchFixture,
  delivery = fixture.prefixDeliveries[0]!,
): NormalizedSubject {
  const subject = NormalizedSubject.empty(fixture.scenario, fixture.roots, fixture.lineage);
  for (const id of delivery) {
    const outcome = subject.deliver(findGroup(fixture, id));
    if (outcome.status !== "applied")
      throw new Error(`normalized prefix ${id} failed: ${JSON.stringify(outcome)}`);
  }
  return subject;
}

export function lateInvalidGroup(): Group {
  return {
    id: "zoe:1",
    actorId: "zoe",
    counter: "1",
    epoch: "1",
    dependencyGroupIds: ["alice:1", "peter:1"],
    operations: [
      { type: "countAdd", id: "zoe:1:0", containerId: "setup:1:4", delta: "7" },
      {
        type: "textMarkAssign",
        id: "zoe:1:1",
        containerId: "setup:1:2",
        scalarIds: ["missing:1:0/0"],
        key: "bad",
        value: { type: "boolean", value: true },
        affinity: { start: "fixed", end: "fixed" },
      },
    ],
  };
}

export function correctedLateGroup(): Group {
  const group = lateInvalidGroup();
  group.operations[1] = {
    type: "textMarkAssign",
    id: "zoe:1:1",
    containerId: "setup:1:2",
    scalarIds: ["seed:1:6/0"],
    key: "good",
    value: { type: "boolean", value: true },
    affinity: { start: "fixed", end: "fixed" },
  };
  return group;
}

export function canonicalResearchOutputs(fixture: ResearchFixture): {
  name: string;
  delivery: string[];
  bytes: string;
}[] {
  const encode = (name: string, delivery: string[], subject: NormalizedSubject) => ({
    name,
    delivery,
    bytes: JSON.stringify(subject.checkpoint()),
  });
  const outputs = fixture.prefixDeliveries.map((delivery, index) =>
    encode(`prefix-${index}`, [...delivery], prefixNormalized(fixture, delivery)),
  );
  for (const suffix of fixture.suffixes) {
    const subject = prefixNormalized(fixture);
    for (const id of suffix.delivery) {
      const result = subject.deliver(findGroup(fixture, id));
      if (result.status !== "applied") {
        throw new Error(`canonical output ${suffix.name} failed: ${JSON.stringify(result)}`);
      }
    }
    outputs.push(encode(`suffix-${suffix.name}`, [...suffix.delivery], subject));
  }
  const restored = prefixNormalized(fixture);
  for (const id of fixture.restoreFlow.beforeRestore) {
    const result = restored.deliver(findGroup(fixture, id));
    if (result.status !== "applied") throw new Error(`canonical restore prefix ${id} failed`);
  }
  restored.restore(fixture.restoreFlow.revision, fixture.restoreFlow.nextEpoch);
  for (const id of fixture.restoreFlow.afterRestore) {
    const result = restored.deliver(findGroup(fixture, id));
    if (result.status !== "applied") throw new Error(`canonical restore suffix ${id} failed`);
  }
  outputs.push(
    encode(
      "restore",
      [
        ...fixture.restoreFlow.beforeRestore,
        `restore:${fixture.restoreFlow.revision}`,
        ...fixture.restoreFlow.afterRestore,
      ],
      restored,
    ),
  );
  return outputs;
}
