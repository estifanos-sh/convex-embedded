export const FORMAT_V1 = "convex-crdt-scenario/v1" as const;
export const MANIFEST_FORMAT_V1 = "convex-crdt-manifest/v1" as const;
export const TRANSITION_FORMAT_V1 = "convex-crdt-transition/v1" as const;

export type ContainerKind = "register" | "count" | "set" | "map" | "sequence" | "text" | "tree";
export interface Container {
  id: string;
  kind: ContainerKind;
}
export interface Manifest {
  format: typeof MANIFEST_FORMAT_V1;
  laws: string[];
  cases: ManifestFile[];
  binding: ManifestFile[];
  transitions: ManifestFile[];
  identity: ManifestFile[];
  maintenance: ManifestFile[];
  capsule: ManifestFile[];
  checkpoint: ManifestFile[];
  limits: ManifestFile[];
  hosted: ManifestFile[];
  codec: ManifestFile[];
  productionCodec: ManifestFile[];
  invalid: ManifestFile[];
}
export interface ManifestFile {
  path: string;
  sha256: string;
}
export const SEMANTIC_PROTOCOL_ERROR_CODES = [
  "emptyGroup",
  "mixedVisibilityGroup",
  "selfDependency",
  "dependencyCycle",
  "unknownDependency",
  "actorChain",
  "crossActorVisibility",
  "rootOperationAlias",
  "containerKindMismatch",
  "unknownReference",
  "noncausalReference",
  "crossContainerReference",
  "referenceKindMismatch",
  "scalarOutOfRange",
  "invalidTextMarkRange",
  "ownerInvalid",
  "ownerPathMismatch",
  "ownerNotUnique",
  "ownershipCycle",
  "targetNotLive",
  "structuralIdentityNotLive",
  "authorTreeCycle",
] as const;
export type SemanticProtocolErrorCode = (typeof SEMANTIC_PROTOCOL_ERROR_CODES)[number];

export function isSemanticProtocolErrorCode(value: unknown): value is SemanticProtocolErrorCode {
  return (SEMANTIC_PROTOCOL_ERROR_CODES as readonly unknown[]).includes(value);
}
export class SemanticProtocolError extends TypeError {
  readonly code: SemanticProtocolErrorCode;

  constructor(code: SemanticProtocolErrorCode, message: string) {
    super(message);
    this.name = "SemanticProtocolError";
    this.code = code;
  }
}

function semanticFailure(code: SemanticProtocolErrorCode, message: string): never {
  throw new SemanticProtocolError(code, message);
}
export interface PrefixAssertion {
  delivery: string[];
  expected: Record<string, unknown>;
}
export interface Scenario {
  format: typeof FORMAT_V1;
  law: string;
  name: string;
  epoch: string;
  containers: Container[];
  groups: Group[];
  deliveries: string[][];
  prefixes: PrefixAssertion[];
  expected: Record<string, unknown>;
}
export interface Group {
  id: string;
  actorId: string;
  counter: string;
  epoch: string;
  dependencyGroupIds: string[];
  operations: Operation[];
}
export type DeliveryOutcome =
  | { status: "applied"; activated: string[] }
  | { status: "pending" }
  | { status: "duplicate"; settlement: "applied" | "rejected"; code?: RejectionCode }
  | { status: "rejected"; code: RejectionCode };
export type RejectionCode = "identityConflict" | "limitExceeded" | "staleEpoch";
export interface TransitionAttempt {
  id: string;
  group: Group;
}
export type TransitionStep =
  | { type: "deliver"; attempt: string; expected: DeliveryOutcome }
  | { type: "observe"; expected: Record<string, unknown> }
  | { type: "reopen" };
export interface TransitionScenario {
  format: typeof TRANSITION_FORMAT_V1;
  laws: string[];
  name: string;
  epoch: string;
  containers: Container[];
  attempts: TransitionAttempt[];
  steps: TransitionStep[];
}

export type CanonicalValue =
  | { type: "null" }
  | { type: "boolean"; value: boolean }
  | { type: "string"; value: string }
  | { type: "integer"; value: string }
  | { type: "float"; bits: string }
  | { type: "bytes"; base64: string }
  | { type: "container"; containerId: string; kind: ContainerKind }
  | { type: "array"; items: CanonicalValue[] }
  | { type: "object"; entries: { key: string; value: CanonicalValue }[] };

type Identified = { id: string };
type InContainer = Identified & { containerId: string };
export type ValuePathSegment = { key: string } | { index: string };
export interface ContainerOwner {
  operationId: string;
  path: ValuePathSegment[];
}
export interface TextMarkAffinity {
  start: "fixed" | "expand";
  end: "fixed" | "expand";
}
export type Operation =
  | (Identified & { type: "containerCreate"; kind: ContainerKind; owner: ContainerOwner })
  | (InContainer & { type: "registerAssign"; value: CanonicalValue })
  | (InContainer & { type: "countAdd"; delta: string })
  | (InContainer & { type: "setAdd"; value: CanonicalValue })
  | (InContainer & { type: "setRetract"; value: CanonicalValue })
  | (InContainer & { type: "mapAssign"; key: string; value: CanonicalValue })
  | (InContainer & { type: "mapRetract"; key: string })
  | (InContainer & {
      type: "sequenceInsert";
      elementId: string;
      afterPositionId: string | null;
      value: CanonicalValue;
    })
  | (InContainer & { type: "sequenceMove"; elementId: string; afterPositionId: string | null })
  | (InContainer & { type: "sequenceRetract"; elementId: string })
  | (InContainer & { type: "textInsert"; afterScalarId: string | null; text: string })
  | (InContainer & { type: "textRetract"; scalarIds: string[] })
  | (InContainer & {
      type: "textMarkAssign";
      scalarIds: string[];
      key: string;
      value: CanonicalValue;
      affinity?: TextMarkAffinity;
    })
  | (InContainer & {
      type: "textMarkRetract";
      scalarIds: string[];
      key: string;
      affinity?: TextMarkAffinity;
    })
  | (InContainer & {
      type: "treeInsert";
      nodeId: string;
      parentNodeId: string | null;
      afterPositionId: string | null;
      value: CanonicalValue;
    })
  | (InContainer & {
      type: "treeMove";
      nodeId: string;
      parentNodeId: string | null;
      afterPositionId: string | null;
    })
  | (InContainer & { type: "treeRetract"; nodeId: string })
  | (Identified & { type: "groupVisibilityAssign"; groupId: string; visible: boolean });

const DECIMAL = /^(0|-?[1-9][0-9]*)$/;
const UNSIGNED = /^(0|[1-9][0-9]*)$/;
const ACTOR = /^[^:]+$/;
const GROUP_ID = /^[^:]+:(0|[1-9][0-9]*)$/;
const OP_ID = /^[^:]+:(0|[1-9][0-9]*):(0|[1-9][0-9]*)$/;
const FLOAT_BITS = /^[0-9a-f]{16}$/;
const SHA256 = /^[0-9a-f]{64}$/;
const CONTAINER_KINDS = new Set<ContainerKind>([
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
]);
const UTF8 = new TextEncoder();

function compareUtf8(left: string, right: string): number {
  const leftBytes = UTF8.encode(left);
  const rightBytes = UTF8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

function isCanonicalBase64(value: string): boolean {
  try {
    return btoa(atob(value)) === value;
  } catch {
    return false;
  }
}

function record(value: unknown, path: string): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new TypeError(`${path} must be an object`);
  return value as Record<string, unknown>;
}
function exact(value: Record<string, unknown>, keys: readonly string[], path: string): void {
  const allowed = new Set(keys);
  for (const key of Object.keys(value))
    if (!allowed.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  for (const key of keys)
    if (!(key in value)) throw new TypeError(`${path}.${key} is required but absent`);
}
function string(value: unknown, path: string): string {
  if (typeof value !== "string") throw new TypeError(`${path} must be a string`);
  if (/[\uD800-\uDFFF]/u.test(value)) throw new TypeError(`${path} contains an unpaired surrogate`);
  return value;
}
function nonempty(value: unknown, path: string): string {
  const parsed = string(value, path);
  if (parsed.length === 0) throw new TypeError(`${path} must not be empty`);
  return parsed;
}
function matching(value: unknown, pattern: RegExp, path: string): string {
  const parsed = string(value, path);
  if (!pattern.test(parsed)) throw new TypeError(`${path} is not canonical`);
  return parsed;
}
function array<T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] {
  if (!Array.isArray(value)) throw new TypeError(`${path} must be an array`);
  return value.map((item, index) => parse(item, `${path}[${index}]`));
}
function unique(items: string[], path: string): string[] {
  if (new Set(items).size !== items.length)
    throw new TypeError(`${path} must contain unique values`);
  return items;
}
function nullableId(value: unknown, path: string): string | null {
  return value === null ? null : matching(value, OP_ID, path);
}
function scalarLength(value: string): number {
  let length = 0;
  for (const _scalar of value) length += 1;
  return length;
}

function canonicalValue(input: unknown, path: string): CanonicalValue {
  const value = record(input, path);
  const type = string(value.type, `${path}.type`);
  switch (type) {
    case "null":
      exact(value, ["type"], path);
      return { type };
    case "boolean":
      exact(value, ["type", "value"], path);
      if (typeof value.value !== "boolean") throw new TypeError(`${path}.value must be a boolean`);
      return { type, value: value.value };
    case "string":
      exact(value, ["type", "value"], path);
      return { type, value: string(value.value, `${path}.value`) };
    case "integer":
      exact(value, ["type", "value"], path);
      return { type, value: matching(value.value, DECIMAL, `${path}.value`) };
    case "float": {
      exact(value, ["type", "bits"], path);
      const bits = matching(value.bits, FLOAT_BITS, `${path}.bits`);
      const exponent = BigInt(`0x${bits}`) & 0x7ff0000000000000n;
      const fraction = BigInt(`0x${bits}`) & 0x000fffffffffffffn;
      if (exponent === 0x7ff0000000000000n && fraction !== 0n && bits !== "7ff8000000000000")
        throw new TypeError(`${path}.bits must use the canonical NaN`);
      return { type, bits };
    }
    case "bytes": {
      exact(value, ["type", "base64"], path);
      const base64 = string(value.base64, `${path}.base64`);
      if (!isCanonicalBase64(base64)) {
        throw new TypeError(`${path}.base64 is not canonical padded base64`);
      }
      return { type, base64 };
    }
    case "container": {
      exact(value, ["type", "containerId", "kind"], path);
      const kind = string(value.kind, `${path}.kind`) as ContainerKind;
      if (!CONTAINER_KINDS.has(kind)) throw new TypeError(`${path}.kind is unknown`);
      return {
        type,
        containerId: matching(value.containerId, OP_ID, `${path}.containerId`),
        kind,
      };
    }
    case "array":
      exact(value, ["type", "items"], path);
      return { type, items: array(value.items, `${path}.items`, canonicalValue) };
    case "object": {
      exact(value, ["type", "entries"], path);
      const entries = array(value.entries, `${path}.entries`, (entry, entryPath) => {
        const item = record(entry, entryPath);
        exact(item, ["key", "value"], entryPath);
        return {
          key: string(item.key, `${entryPath}.key`),
          value: canonicalValue(item.value, `${entryPath}.value`),
        };
      });
      const keys = entries.map(({ key }) => key);
      if (new Set(keys).size !== keys.length)
        throw new TypeError(`${path}.entries has duplicate keys`);
      const sorted = [...keys].sort(compareUtf8);
      if (keys.some((key, index) => key !== sorted[index]))
        throw new TypeError(`${path}.entries must be sorted by UTF-8 bytes`);
      return { type, entries };
    }
    default:
      throw new TypeError(`${path}.type is unknown`);
  }
}

function textMarkAffinity(input: unknown, path: string): TextMarkAffinity {
  const value = record(input, path);
  exact(value, ["start", "end"], path);
  const start = string(value.start, `${path}.start`);
  const end = string(value.end, `${path}.end`);
  if (start !== "fixed" && start !== "expand") {
    throw new TypeError(`${path}.start must be fixed or expand`);
  }
  if (end !== "fixed" && end !== "expand") {
    throw new TypeError(`${path}.end must be fixed or expand`);
  }
  return { start, end };
}

function operation(input: unknown, path: string): Operation {
  const value = record(input, path);
  const type = string(value.type, `${path}.type`);
  const id = matching(value.id, OP_ID, `${path}.id`);
  if (type === "containerCreate") {
    exact(value, ["type", "id", "kind", "owner"], path);
    const kind = string(value.kind, `${path}.kind`) as ContainerKind;
    if (!CONTAINER_KINDS.has(kind)) throw new TypeError(`${path}.kind is unknown`);
    const owner = record(value.owner, `${path}.owner`);
    exact(owner, ["operationId", "path"], `${path}.owner`);
    return {
      type,
      id,
      kind,
      owner: {
        operationId: matching(owner.operationId, OP_ID, `${path}.owner.operationId`),
        path: array(owner.path, `${path}.owner.path`, (segment, segmentPath) => {
          const item = record(segment, segmentPath);
          if ("key" in item) {
            exact(item, ["key"], segmentPath);
            return { key: string(item.key, `${segmentPath}.key`) };
          }
          exact(item, ["index"], segmentPath);
          return { index: matching(item.index, UNSIGNED, `${segmentPath}.index`) };
        }),
      },
    };
  }
  if (type === "groupVisibilityAssign") {
    exact(value, ["type", "id", "groupId", "visible"], path);
    if (typeof value.visible !== "boolean")
      throw new TypeError(`${path}.visible must be a boolean`);
    return {
      type,
      id,
      groupId: matching(value.groupId, GROUP_ID, `${path}.groupId`),
      visible: value.visible,
    };
  }
  const containerId = nonempty(value.containerId, `${path}.containerId`);
  const base = { type, id, containerId };
  switch (type) {
    case "registerAssign":
      exact(value, ["type", "id", "containerId", "value"], path);
      return { ...base, type, value: canonicalValue(value.value, `${path}.value`) };
    case "countAdd":
      exact(value, ["type", "id", "containerId", "delta"], path);
      return { ...base, type, delta: matching(value.delta, DECIMAL, `${path}.delta`) };
    case "setAdd":
      exact(value, ["type", "id", "containerId", "value"], path);
      return { ...base, type, value: canonicalValue(value.value, `${path}.value`) };
    case "setRetract":
      exact(value, ["type", "id", "containerId", "value"], path);
      return {
        ...base,
        type,
        value: canonicalValue(value.value, `${path}.value`),
      };
    case "mapAssign":
      exact(value, ["type", "id", "containerId", "key", "value"], path);
      return {
        ...base,
        type,
        key: string(value.key, `${path}.key`),
        value: canonicalValue(value.value, `${path}.value`),
      };
    case "mapRetract":
      exact(value, ["type", "id", "containerId", "key"], path);
      return {
        ...base,
        type,
        key: string(value.key, `${path}.key`),
      };
    case "sequenceInsert":
      exact(value, ["type", "id", "containerId", "elementId", "afterPositionId", "value"], path);
      return {
        ...base,
        type,
        elementId: matching(value.elementId, OP_ID, `${path}.elementId`),
        afterPositionId: nullableId(value.afterPositionId, `${path}.afterPositionId`),
        value: canonicalValue(value.value, `${path}.value`),
      };
    case "sequenceMove":
      exact(value, ["type", "id", "containerId", "elementId", "afterPositionId"], path);
      return {
        ...base,
        type,
        elementId: matching(value.elementId, OP_ID, `${path}.elementId`),
        afterPositionId: nullableId(value.afterPositionId, `${path}.afterPositionId`),
      };
    case "sequenceRetract":
      exact(value, ["type", "id", "containerId", "elementId"], path);
      return { ...base, type, elementId: matching(value.elementId, OP_ID, `${path}.elementId`) };
    case "textInsert":
      exact(value, ["type", "id", "containerId", "afterScalarId", "text"], path);
      return {
        ...base,
        type,
        afterScalarId:
          value.afterScalarId === null
            ? null
            : nonempty(value.afterScalarId, `${path}.afterScalarId`),
        text: nonempty(value.text, `${path}.text`),
      };
    case "textRetract":
      exact(value, ["type", "id", "containerId", "scalarIds"], path);
      return {
        ...base,
        type,
        scalarIds: unique(
          array(value.scalarIds, `${path}.scalarIds`, nonempty),
          `${path}.scalarIds`,
        ),
      };
    case "textMarkAssign":
      exact(value, ["type", "id", "containerId", "scalarIds", "key", "value", "affinity"], path);
      if (!Array.isArray(value.scalarIds) || value.scalarIds.length === 0) {
        throw new TypeError(`${path}.scalarIds must be nonempty`);
      }
      return {
        ...base,
        type,
        scalarIds: unique(
          array(value.scalarIds, `${path}.scalarIds`, nonempty),
          `${path}.scalarIds`,
        ),
        key: string(value.key, `${path}.key`),
        value: canonicalValue(value.value, `${path}.value`),
        affinity: textMarkAffinity(value.affinity, `${path}.affinity`),
      };
    case "textMarkRetract":
      exact(value, ["type", "id", "containerId", "scalarIds", "key", "affinity"], path);
      if (!Array.isArray(value.scalarIds) || value.scalarIds.length === 0) {
        throw new TypeError(`${path}.scalarIds must be nonempty`);
      }
      return {
        ...base,
        type,
        scalarIds: unique(
          array(value.scalarIds, `${path}.scalarIds`, nonempty),
          `${path}.scalarIds`,
        ),
        key: string(value.key, `${path}.key`),
        affinity: textMarkAffinity(value.affinity, `${path}.affinity`),
      };
    case "treeInsert":
      exact(
        value,
        ["type", "id", "containerId", "nodeId", "parentNodeId", "afterPositionId", "value"],
        path,
      );
      return {
        ...base,
        type,
        nodeId: matching(value.nodeId, OP_ID, `${path}.nodeId`),
        parentNodeId: nullableId(value.parentNodeId, `${path}.parentNodeId`),
        afterPositionId: nullableId(value.afterPositionId, `${path}.afterPositionId`),
        value: canonicalValue(value.value, `${path}.value`),
      };
    case "treeMove":
      exact(
        value,
        ["type", "id", "containerId", "nodeId", "parentNodeId", "afterPositionId"],
        path,
      );
      return {
        ...base,
        type,
        nodeId: matching(value.nodeId, OP_ID, `${path}.nodeId`),
        parentNodeId: nullableId(value.parentNodeId, `${path}.parentNodeId`),
        afterPositionId: nullableId(value.afterPositionId, `${path}.afterPositionId`),
      };
    case "treeRetract":
      exact(value, ["type", "id", "containerId", "nodeId"], path);
      return { ...base, type, nodeId: matching(value.nodeId, OP_ID, `${path}.nodeId`) };
    default:
      throw new TypeError(`${path}.type is unknown`);
  }
}
export function parseGroup(input: unknown, path = "group"): Group {
  const group = record(input, path);
  exact(group, ["id", "actorId", "counter", "epoch", "dependencyGroupIds", "operations"], path);
  return {
    id: matching(group.id, GROUP_ID, `${path}.id`),
    actorId: nonempty(group.actorId, `${path}.actorId`),
    counter: matching(group.counter, UNSIGNED, `${path}.counter`),
    epoch: matching(group.epoch, UNSIGNED, `${path}.epoch`),
    dependencyGroupIds: unique(
      array(group.dependencyGroupIds, `${path}.dependencyGroupIds`, (dependency, dependencyPath) =>
        matching(dependency, GROUP_ID, dependencyPath),
      ),
      `${path}.dependencyGroupIds`,
    ),
    operations: array(group.operations, `${path}.operations`, operation),
  };
}

export function parseManifest(input: unknown): Manifest {
  const value = record(input, "manifest");
  exact(
    value,
    [
      "format",
      "laws",
      "cases",
      "binding",
      "transitions",
      "identity",
      "maintenance",
      "capsule",
      "checkpoint",
      "limits",
      "hosted",
      "codec",
      "productionCodec",
      "invalid",
    ],
    "manifest",
  );
  if (value.format !== MANIFEST_FORMAT_V1) throw new TypeError("manifest.format is unsupported");
  return {
    format: MANIFEST_FORMAT_V1,
    laws: unique(array(value.laws, "manifest.laws", nonempty), "manifest.laws"),
    cases: parseManifestFiles(value.cases, "manifest.cases", "cases"),
    binding: parseManifestFiles(value.binding, "manifest.binding", "binding"),
    transitions: parseManifestFiles(value.transitions, "manifest.transitions", "transitions"),
    identity: parseManifestFiles(value.identity, "manifest.identity", "identity"),
    maintenance: parseManifestFiles(value.maintenance, "manifest.maintenance", "maintenance"),
    capsule: parseManifestFiles(value.capsule, "manifest.capsule", "maintenance"),
    checkpoint: parseManifestFiles(value.checkpoint, "manifest.checkpoint", "maintenance"),
    limits: parseManifestFiles(value.limits, "manifest.limits", ""),
    hosted: parseManifestFiles(value.hosted, "manifest.hosted", "hosted"),
    codec: parseManifestFiles(value.codec, "manifest.codec", "codec"),
    productionCodec: parseManifestFiles(
      value.productionCodec,
      "manifest.productionCodec",
      "production-codec",
    ),
    invalid: parseManifestFiles(value.invalid, "manifest.invalid", "invalid"),
  };
}

function parseManifestFiles(input: unknown, path: string, directory: string): ManifestFile[] {
  const files = array(input, path, (item, itemPath) => {
    const file = record(item, itemPath);
    exact(file, ["path", "sha256"], itemPath);
    const filePath = nonempty(file.path, `${itemPath}.path`);
    // An empty directory names the corpus root, where a file carries no path separator at all.
    const inDirectory =
      directory === "" ? !filePath.includes("/") : filePath.startsWith(`${directory}/`);
    if (
      !inDirectory ||
      !filePath.endsWith(".json") ||
      filePath.includes("..") ||
      filePath.includes("\\")
    ) {
      throw new TypeError(`${itemPath}.path is not confined to ${directory}/`);
    }
    return {
      path: filePath,
      sha256: matching(file.sha256, SHA256, `${itemPath}.sha256`),
    };
  });
  const paths = unique(
    files.map((file) => file.path),
    `${path} paths`,
  );
  for (let index = 1; index < paths.length; index += 1) {
    if (compareUtf8(paths[index - 1]!, paths[index]!) >= 0) {
      throw new TypeError(`${path} must be sorted by UTF-8 path bytes`);
    }
  }
  return files;
}

export function parseScenario(input: unknown): Scenario {
  const value = record(input, "scenario");
  const keys = ["format", "law", "name", "epoch", "containers", "groups", "deliveries", "expected"];
  for (const key of Object.keys(value))
    if (![...keys, "prefixes"].includes(key)) throw new TypeError(`scenario.${key} is not allowed`);
  for (const key of keys)
    if (!(key in value)) throw new TypeError(`scenario.${key} is required but absent`);
  if (value.format !== FORMAT_V1) throw new TypeError("scenario.format is unsupported");
  const containers = array(value.containers, "scenario.containers", (item, path) => {
    const containerId = record(item, path);
    exact(containerId, ["id", "kind"], path);
    const kind = string(containerId.kind, `${path}.kind`) as ContainerKind;
    if (!CONTAINER_KINDS.has(kind)) throw new TypeError(`${path}.kind is unknown`);
    return { id: nonempty(containerId.id, `${path}.id`), kind };
  });
  const groups = array(value.groups, "scenario.groups", parseGroup);
  const observations = (input: unknown, path: string) => record(input, path);
  const scenario: Scenario = {
    format: FORMAT_V1,
    law: nonempty(value.law, "scenario.law"),
    name: nonempty(value.name, "scenario.name"),
    epoch: matching(value.epoch, UNSIGNED, "scenario.epoch"),
    containers,
    groups,
    deliveries: array(value.deliveries, "scenario.deliveries", (delivery, path) =>
      array(delivery, path, (id, idPath) => matching(id, GROUP_ID, idPath)),
    ),
    prefixes:
      value.prefixes === undefined
        ? []
        : array(value.prefixes, "scenario.prefixes", (item, path) => {
            const prefix = record(item, path);
            exact(prefix, ["delivery", "expected"], path);
            return {
              delivery: array(prefix.delivery, `${path}.delivery`, (id, idPath) =>
                matching(id, GROUP_ID, idPath),
              ),
              expected: observations(prefix.expected, `${path}.expected`),
            };
          }),
    expected: observations(value.expected, "scenario.expected"),
  };
  validateScenario(scenario);
  return scenario;
}

function parseOutcome(input: unknown, path: string): DeliveryOutcome {
  const value = record(input, path);
  const status = string(value.status, `${path}.status`);
  if (status === "applied") {
    exact(value, ["status", "activated"], path);
    return {
      status,
      activated: unique(
        array(value.activated, `${path}.activated`, (id, idPath) => matching(id, GROUP_ID, idPath)),
        `${path}.activated`,
      ),
    };
  }
  if (status === "pending") {
    exact(value, ["status"], path);
    return { status };
  }
  if (status === "rejected") {
    exact(value, ["status", "code"], path);
    const code = string(value.code, `${path}.code`);
    if (code !== "identityConflict" && code !== "limitExceeded" && code !== "staleEpoch") {
      throw new TypeError(`${path}.code is unknown`);
    }
    return { status, code };
  }
  if (status === "duplicate") {
    const settlement = string(value.settlement, `${path}.settlement`);
    if (settlement === "applied") {
      exact(value, ["status", "settlement"], path);
      return { status, settlement };
    }
    if (settlement === "rejected") {
      exact(value, ["status", "settlement", "code"], path);
      const code = string(value.code, `${path}.code`);
      if (code !== "identityConflict" && code !== "limitExceeded" && code !== "staleEpoch") {
        throw new TypeError(`${path}.code is unknown`);
      }
      return { status, settlement, code };
    }
    throw new TypeError(`${path}.settlement is unknown`);
  }
  throw new TypeError(`${path}.status is unknown`);
}

export function parseTransitionScenario(input: unknown): TransitionScenario {
  const value = record(input, "transition");
  exact(
    value,
    ["format", "laws", "name", "epoch", "containers", "attempts", "steps"],
    "transition",
  );
  if (value.format !== TRANSITION_FORMAT_V1) {
    throw new TypeError("transition.format is unsupported");
  }
  const containers = array(value.containers, "transition.containers", (item, path) => {
    const containerId = record(item, path);
    exact(containerId, ["id", "kind"], path);
    const kind = string(containerId.kind, `${path}.kind`) as ContainerKind;
    if (!CONTAINER_KINDS.has(kind)) throw new TypeError(`${path}.kind is unknown`);
    return { id: nonempty(containerId.id, `${path}.id`), kind };
  });
  if (containers.length !== 1) {
    throw new TypeError("transition.containers must contain exactly one root");
  }
  const attempts = array(value.attempts, "transition.attempts", (item, path) => {
    const attempt = record(item, path);
    exact(attempt, ["id", "group"], path);
    return {
      id: nonempty(attempt.id, `${path}.id`),
      group: parseGroup(attempt.group, `${path}.group`),
    };
  });
  if (new Set(attempts.map(({ id }) => id)).size !== attempts.length) {
    throw new TypeError("transition.attempts contains duplicate attempt ids");
  }
  const steps = array(value.steps, "transition.steps", (item, path): TransitionStep => {
    const step = record(item, path);
    const type = string(step.type, `${path}.type`);
    if (type === "deliver") {
      exact(step, ["type", "attempt", "expected"], path);
      return {
        type,
        attempt: nonempty(step.attempt, `${path}.attempt`),
        expected: parseOutcome(step.expected, `${path}.expected`),
      };
    }
    if (type === "observe") {
      exact(step, ["type", "expected"], path);
      return { type, expected: record(step.expected, `${path}.expected`) };
    }
    if (type === "reopen") {
      exact(step, ["type"], path);
      return { type };
    }
    throw new TypeError(`${path}.type is unknown`);
  });
  const transition: TransitionScenario = {
    format: TRANSITION_FORMAT_V1,
    laws: unique(array(value.laws, "transition.laws", nonempty), "transition.laws"),
    name: nonempty(value.name, "transition.name"),
    epoch: matching(value.epoch, UNSIGNED, "transition.epoch"),
    containers,
    attempts,
    steps,
  };
  const attemptsById = new Map(attempts.map((attempt) => [attempt.id, attempt]));
  for (const step of steps) {
    if (step.type === "deliver" && !attemptsById.has(step.attempt)) {
      throw new TypeError(`transition step names unknown attempt ${step.attempt}`);
    }
  }
  const baseGroups = new Map<string, Group>();
  for (const attempt of attempts) {
    if (!baseGroups.has(attempt.group.id)) baseGroups.set(attempt.group.id, attempt.group);
  }
  for (const attempt of attempts) {
    const candidateGroups = new Map(baseGroups);
    candidateGroups.set(attempt.group.id, attempt.group);
    validateScenario({
      format: FORMAT_V1,
      law: transition.laws[0] ?? "transition",
      name: transition.name,
      epoch: transition.epoch,
      containers,
      groups: [...candidateGroups.values()],
      deliveries: [],
      prefixes: [],
      expected: {},
    });
  }
  return transition;
}

function operationKind(operation: Operation): ContainerKind | undefined {
  switch (operation.type) {
    case "containerCreate":
      return undefined;
    case "registerAssign":
      return "register";
    case "countAdd":
      return "count";
    case "setAdd":
    case "setRetract":
      return "set";
    case "mapAssign":
    case "mapRetract":
      return "map";
    case "sequenceInsert":
    case "sequenceMove":
    case "sequenceRetract":
      return "sequence";
    case "textInsert":
    case "textRetract":
    case "textMarkAssign":
    case "textMarkRetract":
      return "text";
    case "treeInsert":
    case "treeMove":
    case "treeRetract":
      return "tree";
    case "groupVisibilityAssign":
      return undefined;
  }
}

function validateScenario(scenario: Scenario): void {
  if (scenario.containers.length !== 1) {
    throw new TypeError("scenario.containers must contain exactly one root");
  }
  const rootContainers = new Set(scenario.containers.map(({ id }) => id));
  const containers = new Map(
    scenario.containers.map((containerId) => [containerId.id, containerId]),
  );
  if (containers.size !== scenario.containers.length) {
    throw new TypeError("scenario.containers contains duplicate ids");
  }
  const groups = new Map(scenario.groups.map((group) => [group.id, group]));
  if (groups.size !== scenario.groups.length)
    throw new TypeError("scenario.groups contains duplicate ids");
  const operationIds = new Set<string>();
  for (const group of scenario.groups) {
    for (const operation of group.operations) {
      if (operation.type !== "containerCreate") continue;
      if (containers.has(operation.id)) {
        throw new TypeError(
          `dynamic containerId ${operation.id} collides with another containerId`,
        );
      }
      containers.set(operation.id, { id: operation.id, kind: operation.kind });
    }
  }
  // Complete up front rather than accumulated by the loop below, which fills as it visits: an
  // operation may name a containerId an operation later in the scenario owns, and telling a
  // wrong-kind reference from an absent one needs every id, not the ones seen so far.
  const authoredOperationIds = new Set(
    scenario.groups.flatMap((group) => group.operations.map((operation) => operation.id)),
  );
  for (const group of scenario.groups) {
    if (!ACTOR.test(group.actorId))
      throw new TypeError(`group ${group.id} has a non-canonical actorId`);
    if (group.id !== `${group.actorId}:${group.counter}`) {
      throw new TypeError(`group ${group.id} does not match its actorId and counter`);
    }
    if (!UNSIGNED.test(group.epoch)) {
      throw new TypeError(`group ${group.id} has a non-canonical epoch`);
    }
    if (group.operations.length === 0) {
      semanticFailure("emptyGroup", `group ${group.id} must not be empty`);
    }
    const controls = group.operations.filter(
      (operation) => operation.type === "groupVisibilityAssign",
    );
    if (controls.length > 0 && (controls.length !== 1 || group.operations.length !== 1)) {
      semanticFailure(
        "mixedVisibilityGroup",
        `group ${group.id} must be either one visibility operation or authored operations`,
      );
    }
    group.operations.forEach((operation, ordinal) => {
      if (operation.id !== `${group.actorId}:${group.counter}:${ordinal}`) {
        throw new TypeError(`operation ${operation.id} does not match its group and ordinal`);
      }
      if (operationIds.has(operation.id))
        throw new TypeError(`duplicate operation ${operation.id}`);
      if (rootContainers.has(operation.id)) {
        semanticFailure(
          "rootOperationAlias",
          `root containerId ${operation.id} aliases an operation id`,
        );
      }
      operationIds.add(operation.id);
      const kind = operationKind(operation);
      if (kind !== undefined) {
        if (!("containerId" in operation))
          throw new TypeError(`operation ${operation.id} has no containerId`);
        const containerId = containers.get(operation.containerId);
        if (containerId === undefined) {
          // Same split as the owned-reference pass: an id that names a real operation of another
          // kind is a kind mismatch, and only an id naming nothing is unknown.
          if (authoredOperationIds.has(operation.containerId)) {
            semanticFailure(
              "referenceKindMismatch",
              `operation ${operation.id} names a containerId that creates no container`,
            );
          }
          semanticFailure(
            "unknownReference",
            `operation ${operation.id} names an unknown containerId`,
          );
        }
        if (containerId.kind !== kind) {
          semanticFailure(
            "containerKindMismatch",
            `operation ${operation.id} has the wrong containerId kind`,
          );
        }
      }
      if (operation.type === "sequenceInsert" && operation.elementId !== operation.id) {
        throw new TypeError(`sequence insertion ${operation.id} must derive its elementId id`);
      }
      if (operation.type === "treeInsert" && operation.nodeId !== operation.id) {
        throw new TypeError(`tree insertion ${operation.id} must derive its nodeId id`);
      }
    });
    for (const dependency of group.dependencyGroupIds) {
      if (!groups.has(dependency)) {
        semanticFailure(
          "unknownDependency",
          `group ${group.id} has unknown dependency ${dependency}`,
        );
      }
      if (dependency === group.id) {
        semanticFailure("selfDependency", `group ${group.id} depends on itself`);
      }
    }
  }
  const dependsOn = (group: Group, groupId: string, visiting = new Set<string>()): boolean => {
    if (group.dependencyGroupIds.includes(groupId)) return true;
    if (visiting.has(group.id)) {
      semanticFailure("dependencyCycle", `dependency cycle at ${group.id}`);
    }
    visiting.add(group.id);
    const found = group.dependencyGroupIds.some((id) =>
      dependsOn(groups.get(id)!, groupId, visiting),
    );
    visiting.delete(group.id);
    return found;
  };
  for (const group of scenario.groups) {
    dependsOn(group, "__cycle_check__");
    const control = group.operations[0];
    if (control?.type !== "groupVisibilityAssign") continue;
    const groupId = groups.get(control.groupId);
    if (groupId === undefined) {
      semanticFailure("unknownReference", `visibility group ${group.id} has unknown groupId`);
    }
    if (groupId.operations.some((operation) => operation.type === "groupVisibilityAssign")) {
      semanticFailure(
        "referenceKindMismatch",
        `visibility group ${group.id} targets another visibility group`,
      );
    }
    if (groupId.actorId !== group.actorId) {
      semanticFailure(
        "crossActorVisibility",
        `visibility group ${group.id} crosses actorId sessions`,
      );
    }
    if (!dependsOn(group, groupId.id)) {
      semanticFailure(
        "noncausalReference",
        `visibility groupId ${groupId.id} does not causally precede ${group.id}`,
      );
    }
  }
  const actorGroups = new Map<string, Group[]>();
  for (const group of scenario.groups) {
    const key = `${group.epoch}\u0000${group.actorId}`;
    const authored = actorGroups.get(key) ?? [];
    authored.push(group);
    actorGroups.set(key, authored);
  }
  for (const authored of actorGroups.values()) {
    authored.sort((left, right) => {
      const leftCounter = BigInt(left.counter);
      const rightCounter = BigInt(right.counter);
      return leftCounter < rightCounter ? -1 : leftCounter > rightCounter ? 1 : 0;
    });
    for (let index = 1; index < authored.length; index += 1) {
      const previous = authored[index - 1]!;
      const current = authored[index]!;
      if (previous.counter === current.counter) {
        semanticFailure("actorChain", `actorId counter ${current.counter} is reused`);
      }
      if (!dependsOn(current, previous.id)) {
        semanticFailure(
          "actorChain",
          `group ${current.id} does not causally chain its actorId predecessor`,
        );
      }
    }
  }
  for (const delivery of scenario.deliveries) {
    for (const id of delivery)
      if (!groups.has(id)) throw new TypeError(`delivery names unknown group ${id}`);
  }
  for (const prefix of scenario.prefixes) {
    for (const id of prefix.delivery) {
      if (!groups.has(id)) throw new TypeError(`prefix delivery names unknown group ${id}`);
    }
  }
  validateReferences(scenario, rootContainers, dependsOn);
}

type LocatedProtocolOperation = { group: Group; ordinal: number; operation: Operation };
type ProtocolPriority = readonly [bigint, string, bigint, bigint];

function compareProtocolPriority(left: ProtocolPriority, right: ProtocolPriority): number {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  const actorId = compareUtf8(left[1], right[1]);
  if (actorId !== 0) return actorId;
  if (left[2] !== right[2]) return left[2] < right[2] ? -1 : 1;
  return left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0;
}

function validateReferences(
  scenario: Scenario,
  rootContainers: ReadonlySet<string>,
  dependsOn: (group: Group, groupId: string, visiting?: Set<string>) => boolean,
): void {
  const operations = new Map<string, LocatedProtocolOperation>();
  for (const group of scenario.groups) {
    group.operations.forEach((operation, ordinal) => {
      operations.set(operation.id, { group, ordinal, operation });
    });
  }
  const groups = new Map(scenario.groups.map((group) => [group.id, group]));
  const heights = new Map<string, bigint>();
  const height = (group: Group): bigint => {
    const cached = heights.get(group.id);
    if (cached !== undefined) return cached;
    const value = group.dependencyGroupIds.reduce((maximum, dependency) => {
      const candidate = height(groups.get(dependency)!) + 1n;
      return candidate > maximum ? candidate : maximum;
    }, 0n);
    heights.set(group.id, value);
    return value;
  };
  const locatedPriority = (located: LocatedProtocolOperation): ProtocolPriority => [
    height(located.group),
    located.group.actorId,
    BigInt(located.group.counter),
    BigInt(located.ordinal),
  ];
  const maximum = <T extends LocatedProtocolOperation>(items: readonly T[]): T | undefined =>
    items.reduce<T | undefined>(
      (winner, item) =>
        winner === undefined ||
        compareProtocolPriority(locatedPriority(winner), locatedPriority(item)) < 0
          ? item
          : winner,
      undefined,
    );
  const operationValue = (operation: Operation): CanonicalValue | undefined => {
    switch (operation.type) {
      case "registerAssign":
      case "setAdd":
      case "mapAssign":
      case "sequenceInsert":
      case "treeInsert":
      case "textMarkAssign":
        return operation.value;
      default:
        return undefined;
    }
  };
  const ownedValueOperation = (
    operation: Operation,
  ): operation is Extract<
    Operation,
    { type: "registerAssign" | "setAdd" | "mapAssign" | "sequenceInsert" | "treeInsert" }
  > =>
    operation.type === "registerAssign" ||
    operation.type === "setAdd" ||
    operation.type === "mapAssign" ||
    operation.type === "sequenceInsert" ||
    operation.type === "treeInsert";
  let retractionCoverage: (source: LocatedProtocolOperation) => ReadonlySet<string>;
  const materializedOwnerOperations = (
    kind: ContainerKind,
    scoped: readonly LocatedProtocolOperation[],
  ): ReadonlySet<string> => {
    if (kind === "register") {
      const winner = maximum(
        scoped.filter(
          (
            item,
          ): item is LocatedProtocolOperation & {
            operation: Extract<Operation, { type: "registerAssign" }>;
          } => item.operation.type === "registerAssign",
        ),
      );
      return new Set(winner === undefined ? [] : [winner.operation.id]);
    }
    if (kind === "set") {
      const retracted = new Set<string>();
      for (const item of scoped) {
        if (item.operation.type === "setRetract") {
          for (const id of retractionCoverage(item)) retracted.add(id);
        }
      }
      return new Set(
        scoped.flatMap(({ operation }) =>
          operation.type === "setAdd" && !retracted.has(operation.id) ? [operation.id] : [],
        ),
      );
    }
    if (kind === "map") {
      const retracted = new Set<string>();
      const assignments = scoped.filter(
        (
          item,
        ): item is LocatedProtocolOperation & {
          operation: Extract<Operation, { type: "mapAssign" }>;
        } => {
          if (item.operation.type === "mapRetract") {
            for (const id of retractionCoverage(item)) retracted.add(id);
          }
          return item.operation.type === "mapAssign";
        },
      );
      const result = new Set<string>();
      for (const key of new Set(assignments.map(({ operation }) => operation.key))) {
        const winner = maximum(
          assignments.filter(
            ({ operation }) => operation.key === key && !retracted.has(operation.id),
          ),
        );
        if (winner !== undefined) result.add(winner.operation.id);
      }
      return result;
    }
    if (kind === "sequence") {
      type Placement = LocatedProtocolOperation & {
        operation: Extract<Operation, { type: "sequenceInsert" | "sequenceMove" }>;
      };
      const placements = scoped.filter(
        (item): item is Placement =>
          item.operation.type === "sequenceInsert" || item.operation.type === "sequenceMove",
      );
      const inserted = new Set(
        placements.flatMap(({ operation }) =>
          operation.type === "sequenceInsert" ? [operation.elementId] : [],
        ),
      );
      const retracted = new Set(
        scoped.flatMap(({ operation }) =>
          operation.type === "sequenceRetract" ? [operation.elementId] : [],
        ),
      );
      const winners = new Map<string, Placement>();
      for (const placement of placements) {
        if (!inserted.has(placement.operation.elementId)) continue;
        const previous = winners.get(placement.operation.elementId);
        if (
          previous === undefined ||
          compareProtocolPriority(locatedPriority(previous), locatedPriority(placement)) < 0
        ) {
          winners.set(placement.operation.elementId, placement);
        }
      }
      const byAnchor = new Map<string | null, Placement[]>();
      for (const placement of placements) {
        const bucket = byAnchor.get(placement.operation.afterPositionId) ?? [];
        bucket.push(placement);
        byAnchor.set(placement.operation.afterPositionId, bucket);
      }
      const result = new Set<string>();
      const visiting = new Set<string>();
      const visit = (anchor: string | null): void => {
        for (const placement of byAnchor.get(anchor) ?? []) {
          if (visiting.has(placement.operation.id)) continue;
          visiting.add(placement.operation.id);
          if (
            winners.get(placement.operation.elementId)?.operation.id === placement.operation.id &&
            !retracted.has(placement.operation.elementId)
          ) {
            result.add(placement.operation.elementId);
          }
          visit(placement.operation.id);
          visiting.delete(placement.operation.id);
        }
      };
      visit(null);
      return result;
    }
    if (kind === "tree") {
      type Placement = LocatedProtocolOperation & {
        operation: Extract<Operation, { type: "treeInsert" | "treeMove" }>;
      };
      const placements = scoped.filter(
        (item): item is Placement =>
          item.operation.type === "treeInsert" || item.operation.type === "treeMove",
      );
      const nodes = new Set(
        placements.flatMap(({ operation }) =>
          operation.type === "treeInsert" ? [operation.nodeId] : [],
        ),
      );
      const retracted = new Set(
        scoped.flatMap(({ operation }) =>
          operation.type === "treeRetract" ? [operation.nodeId] : [],
        ),
      );
      const candidates = new Map<string, Placement[]>();
      for (const placement of placements) {
        if (!nodes.has(placement.operation.nodeId)) continue;
        const bucket = candidates.get(placement.operation.nodeId) ?? [];
        bucket.push(placement);
        bucket.sort((left, right) =>
          compareProtocolPriority(locatedPriority(right), locatedPriority(left)),
        );
        candidates.set(placement.operation.nodeId, bucket);
      }
      const selectedIndex = new Map([...nodes].map((nodeId) => [nodeId, 0]));
      const selected = (nodeId: string): Placement | undefined =>
        candidates.get(nodeId)?.[selectedIndex.get(nodeId) ?? 0];
      while (true) {
        let cycle: string[] | undefined;
        for (const start of nodes) {
          const path: string[] = [];
          const positions = new Map<string, number>();
          let cursor: string | null = start;
          while (cursor !== null && nodes.has(cursor)) {
            const position = positions.get(cursor);
            if (position !== undefined) {
              cycle = path.slice(position);
              break;
            }
            positions.set(cursor, path.length);
            path.push(cursor);
            cursor = selected(cursor)?.operation.parentNodeId ?? null;
          }
          if (cycle !== undefined) break;
        }
        if (cycle === undefined) break;
        const loser = cycle
          .map((nodeId) => ({ nodeId, placement: selected(nodeId)! }))
          .reduce((left, right) =>
            compareProtocolPriority(
              locatedPriority(left.placement),
              locatedPriority(right.placement),
            ) <= 0
              ? left
              : right,
          );
        selectedIndex.set(loser.nodeId, (selectedIndex.get(loser.nodeId) ?? 0) + 1);
      }
      const result = new Set<string>();
      for (const nodeId of nodes) {
        let cursor: string | null = nodeId;
        const seen = new Set<string>();
        let hidden = false;
        while (cursor !== null && !seen.has(cursor)) {
          if (retracted.has(cursor)) {
            hidden = true;
            break;
          }
          seen.add(cursor);
          cursor = selected(cursor)?.operation.parentNodeId ?? null;
        }
        if (!hidden) result.add(nodeId);
      }
      return result;
    }
    return new Set();
  };
  const valueAtPath = (
    value: CanonicalValue,
    path: readonly ValuePathSegment[],
  ): CanonicalValue | undefined => {
    let cursor: CanonicalValue | undefined = value;
    for (const segment of path) {
      if ("key" in segment) {
        if (cursor?.type !== "object") return undefined;
        cursor = cursor.entries.find(({ key }) => key === segment.key)?.value;
      } else {
        if (cursor?.type !== "array") return undefined;
        const index = Number(segment.index);
        if (!Number.isSafeInteger(index)) return undefined;
        cursor = cursor.items[index];
      }
    }
    return cursor;
  };
  const occurrences = new Map<
    string,
    {
      source: LocatedProtocolOperation;
      path: ValuePathSegment[];
      value: Extract<CanonicalValue, { type: "container" }>;
    }[]
  >();
  const walkValue = (
    source: LocatedProtocolOperation,
    value: CanonicalValue,
    path: ValuePathSegment[] = [],
  ): void => {
    if (value.type === "container") {
      const found = occurrences.get(value.containerId) ?? [];
      found.push({ source, path, value });
      occurrences.set(value.containerId, found);
    } else if (value.type === "array") {
      value.items.forEach((item, index) =>
        walkValue(source, item, [...path, { index: `${index}` }]),
      );
    } else if (value.type === "object") {
      for (const entry of value.entries)
        walkValue(source, entry.value, [...path, { key: entry.key }]);
    }
  };
  for (const source of operations.values()) {
    const value = operationValue(source.operation);
    if (value !== undefined) walkValue(source, value);
  }
  const ownership = new Map<string, string>();
  for (const source of operations.values()) {
    if (source.operation.type !== "containerCreate") continue;
    const create = source.operation;
    const owner = operations.get(create.owner.operationId);
    if (
      owner === undefined ||
      owner.group.id !== source.group.id ||
      !ownedValueOperation(owner.operation)
    ) {
      semanticFailure("ownerInvalid", `${create.id} has an invalid containerId owner operation`);
    }
    const atPath = valueAtPath(owner.operation.value, create.owner.path);
    if (
      atPath?.type !== "container" ||
      atPath.containerId !== create.id ||
      atPath.kind !== create.kind
    ) {
      semanticFailure(
        "ownerPathMismatch",
        `${create.id} owner path does not resolve to its typed containerId reference`,
      );
    }
    const found = occurrences.get(create.id) ?? [];
    if (
      found.length !== 1 ||
      found[0]!.source.operation.id !== owner.operation.id ||
      JSON.stringify(found[0]!.path) !== JSON.stringify(create.owner.path)
    ) {
      semanticFailure(
        "ownerNotUnique",
        `${create.id} must have exactly one matching owner reference`,
      );
    }
    if (!("containerId" in owner.operation)) {
      semanticFailure("ownerInvalid", `${create.id} owner does not belong to a containerId`);
    }
    ownership.set(create.id, owner.operation.containerId);
  }
  for (const [id, found] of occurrences) {
    const creator = operations.get(id);
    // Three distinct faults, and they settle under two codes rather than one: only an id naming
    // no operation at all is unknown. A root container, an operation of another kind, and a
    // reference outside a value position all name something that exists and is not an owned
    // dynamic container, which is a kind mismatch.
    // Root first: a root container is declared rather than created, so it names no operation, and
    // testing for a missing creator ahead of it would report the wrong fault for a container that
    // plainly exists.
    if (rootContainers.has(id)) {
      semanticFailure(
        "referenceKindMismatch",
        `${id} is a root containerId and cannot be published as an owned reference`,
      );
    }
    if (creator === undefined) {
      semanticFailure("unknownReference", `${id} names no operation to own a container`);
    }
    // Shadowed: a create whose owner operation is not a value operation is refused as ownerInvalid
    // before this pass runs, so no admissible scenario reaches it. Kept as this pass's own
    // precondition — it is what makes the occurrence set meaningful.
    if (found.some(({ source }) => !ownedValueOperation(source.operation))) {
      semanticFailure(
        "referenceKindMismatch",
        `${id} is referenced outside an owned value position`,
      );
    }
  }
  for (const child of ownership.keys()) {
    const seen = new Set<string>();
    let cursor: string | undefined = child;
    while (cursor !== undefined && ownership.has(cursor)) {
      if (seen.has(cursor)) {
        semanticFailure("ownershipCycle", `dynamic containerId ownership cycle at ${cursor}`);
      }
      seen.add(cursor);
      cursor = ownership.get(cursor);
    }
  }
  const known = (source: LocatedProtocolOperation, groupId: LocatedProtocolOperation): boolean =>
    (source.group.id === groupId.group.id && groupId.ordinal < source.ordinal) ||
    dependsOn(source.group, groupId.group.id);
  const reference = (
    source: LocatedProtocolOperation,
    id: string,
    description: string,
  ): LocatedProtocolOperation => {
    const groupId = operations.get(id);
    if (groupId === undefined) {
      semanticFailure(
        "unknownReference",
        `${source.operation.id} names unknown ${description} ${id}`,
      );
    }
    if (!known(source, groupId)) {
      semanticFailure(
        "noncausalReference",
        `${source.operation.id} names noncausal ${description} ${id}`,
      );
    }
    return groupId;
  };
  const sameContainer = (
    source: LocatedProtocolOperation,
    groupId: LocatedProtocolOperation,
    description: string,
  ): void => {
    if (
      !("containerId" in source.operation) ||
      !("containerId" in groupId.operation) ||
      source.operation.containerId !== groupId.operation.containerId
    ) {
      semanticFailure(
        "crossContainerReference",
        `${source.operation.id} names cross-containerId ${description}`,
      );
    }
  };
  const scalar = (source: LocatedProtocolOperation, id: string): void => {
    const separator = id.lastIndexOf("/");
    if (separator < 1 || !UNSIGNED.test(id.slice(separator + 1))) {
      throw new TypeError(`${source.operation.id} has malformed scalar ${id}`);
    }
    const insert = reference(source, id.slice(0, separator), "text insertion");
    sameContainer(source, insert, "text scalar");
    if (insert.operation.type !== "textInsert") {
      semanticFailure(
        "referenceKindMismatch",
        `${source.operation.id} scalar does not name a text insertion`,
      );
    }
    const offset = Number(id.slice(separator + 1));
    if (!Number.isSafeInteger(offset) || offset >= scalarLength(insert.operation.text)) {
      semanticFailure("scalarOutOfRange", `${source.operation.id} scalar offset is out of range`);
    }
  };
  const containerReference = (
    source: LocatedProtocolOperation,
    containerId: string,
    description: string,
  ): void => {
    if (rootContainers.has(containerId)) return;
    const creator = reference(source, containerId, description);
    // The single site that decides a wrong-kind container reference, and the one both subjects
    // now agree on. It used to be shadowed by the ownership pass, which answered unknownReference
    // for a disjunction covering absent-creator, root-id, and wrong-kind alike; splitting that
    // disjunction by fault left this check owning the wrong-kind case, and the redundant copy in
    // the ownership pass was removed rather than kept as a second unfalsifiable answer.
    if (creator.operation.type !== "containerCreate") {
      semanticFailure(
        "referenceKindMismatch",
        `${source.operation.id} names a non-containerId ${description}`,
      );
    }
  };
  const valueReferences = (source: LocatedProtocolOperation, value: CanonicalValue): void => {
    if (value.type === "container")
      containerReference(source, value.containerId, "container reference");
    else if (value.type === "array") for (const item of value.items) valueReferences(source, item);
    else if (value.type === "object") {
      for (const entry of value.entries) valueReferences(source, entry.value);
    }
  };
  const authorView = (source: LocatedProtocolOperation): LocatedProtocolOperation[] => {
    const causalGroups = scenario.groups.filter((candidate) =>
      dependsOn(source.group, candidate.id),
    );
    const controls = new Map<string, Extract<Operation, { type: "groupVisibilityAssign" }>>();
    for (const group of causalGroups) {
      const control = group.operations[0];
      if (control?.type !== "groupVisibilityAssign") continue;
      const previous = controls.get(control.groupId);
      if (
        previous === undefined ||
        BigInt(previous.id.slice(previous.id.indexOf(":") + 1, previous.id.lastIndexOf(":"))) <
          BigInt(group.counter)
      ) {
        controls.set(control.groupId, control);
      }
    }
    const result: LocatedProtocolOperation[] = [];
    for (const group of causalGroups) {
      if (controls.get(group.id)?.visible === false) continue;
      group.operations.forEach((operation, ordinal) => {
        if (operation.type !== "groupVisibilityAssign") result.push({ group, ordinal, operation });
      });
    }
    source.group.operations.slice(0, source.ordinal).forEach((operation, ordinal) => {
      if (operation.type !== "groupVisibilityAssign")
        result.push({ group: source.group, ordinal, operation });
    });
    return result;
  };
  const visibleTextAtAuthorCut = (source: LocatedProtocolOperation): string[] => {
    if (!("containerId" in source.operation)) return [];
    const containerId = source.operation.containerId;
    type AuthorScalar = {
      id: string;
      after: string | null;
      source: LocatedProtocolOperation;
    };
    const view = authorView(source).filter(
      ({ operation }) => "containerId" in operation && operation.containerId === containerId,
    );
    const scalars: AuthorScalar[] = [];
    for (const item of view) {
      if (item.operation.type !== "textInsert") continue;
      let after = item.operation.afterScalarId;
      let offset = 0;
      for (const _value of item.operation.text) {
        const id = `${item.operation.id}/${offset}`;
        scalars.push({ id, after, source: item });
        after = id;
        offset += 1;
      }
    }
    const children = new Map<string | null, AuthorScalar[]>();
    for (const scalar of scalars) {
      const bucket = children.get(scalar.after) ?? [];
      bucket.push(scalar);
      children.set(scalar.after, bucket);
    }
    for (const bucket of children.values()) {
      bucket.sort((left, right) =>
        compareProtocolPriority(locatedPriority(right.source), locatedPriority(left.source)),
      );
    }
    const ordered: string[] = [];
    const visit = (anchor: string | null): void => {
      for (const scalar of children.get(anchor) ?? []) {
        ordered.push(scalar.id);
        visit(scalar.id);
      }
    };
    visit(null);
    const retracted = new Set(
      view.flatMap(({ operation }) =>
        operation.type === "textRetract" ? operation.scalarIds : [],
      ),
    );
    return ordered.filter((id) => !retracted.has(id));
  };
  const requireContiguousTextMarkRange = (source: LocatedProtocolOperation): void => {
    if (source.operation.type !== "textMarkAssign" && source.operation.type !== "textMarkRetract") {
      return;
    }
    const visible = visibleTextAtAuthorCut(source);
    const first = visible.indexOf(source.operation.scalarIds[0]!);
    if (
      first < 0 ||
      source.operation.scalarIds.some((id, index) => visible[first + index] !== id)
    ) {
      semanticFailure(
        "invalidTextMarkRange",
        `${source.operation.id} scalarIds must be one contiguous frozen-visible range`,
      );
    }
  };
  let liveContainers: (view: readonly LocatedProtocolOperation[]) => ReadonlySet<string>;
  const coverage = new Map<string, ReadonlySet<string>>();
  const derivingCoverage = new Set<string>();
  retractionCoverage = (source): ReadonlySet<string> => {
    const cached = coverage.get(source.operation.id);
    if (cached !== undefined) return cached;
    if (derivingCoverage.has(source.operation.id)) {
      throw new TypeError(`retraction coverage cycle at ${source.operation.id}`);
    }
    derivingCoverage.add(source.operation.id);
    const view = authorView(source);
    const activeContainers = liveContainers(view);
    const retracted = new Set<string>();
    for (const prior of view) {
      if (prior.operation.type === "setRetract" || prior.operation.type === "mapRetract") {
        for (const id of retractionCoverage(prior)) retracted.add(id);
      }
    }
    const operation = source.operation;
    const result = new Set(
      view.flatMap(({ operation: prior }) => {
        if (!("containerId" in prior) || !activeContainers.has(prior.containerId)) return [];
        if (
          operation.type === "setRetract" &&
          prior.type === "setAdd" &&
          prior.containerId === operation.containerId &&
          JSON.stringify(prior.value) === JSON.stringify(operation.value) &&
          !retracted.has(prior.id)
        ) {
          return [prior.id];
        }
        if (
          operation.type === "mapRetract" &&
          prior.type === "mapAssign" &&
          prior.containerId === operation.containerId &&
          prior.key === operation.key &&
          !retracted.has(prior.id)
        ) {
          return [prior.id];
        }
        return [];
      }),
    );
    derivingCoverage.delete(source.operation.id);
    coverage.set(source.operation.id, result);
    return result;
  };
  liveContainers = (view): ReadonlySet<string> => {
    const active = new Set(rootContainers);
    const creates = new Map<
      string,
      LocatedProtocolOperation & {
        operation: Extract<Operation, { type: "containerCreate" }>;
      }
    >();
    for (const item of view) {
      if (item.operation.type === "containerCreate") {
        creates.set(
          item.operation.id,
          item as LocatedProtocolOperation & {
            operation: Extract<Operation, { type: "containerCreate" }>;
          },
        );
      }
    }
    let changed = true;
    while (changed) {
      changed = false;
      for (const containerId of active) {
        const kind =
          scenario.containers.find(({ id }) => id === containerId)?.kind ??
          creates.get(containerId)?.operation.kind;
        if (kind === undefined) continue;
        const scoped = view.filter(
          ({ operation }) => "containerId" in operation && operation.containerId === containerId,
        );
        const materialized = materializedOwnerOperations(kind, scoped);
        for (const [id, create] of creates) {
          if (!active.has(id) && materialized.has(create.operation.owner.operationId)) {
            active.add(id);
            changed = true;
          }
        }
      }
    }
    return active;
  };
  const liveAtGroupStart = new Map<string, ReadonlySet<string>>();
  const groupStart = (source: LocatedProtocolOperation): ReadonlySet<string> => {
    const cached = liveAtGroupStart.get(source.group.id);
    if (cached !== undefined) return cached;
    const active = liveContainers(authorView({ ...source, ordinal: 0 }));
    liveAtGroupStart.set(source.group.id, active);
    return active;
  };
  const requireLiveTarget = (source: LocatedProtocolOperation): void => {
    if (!("containerId" in source.operation) || rootContainers.has(source.operation.containerId)) {
      return;
    }
    const live = groupStart(source);
    if (live.has(source.operation.containerId)) return;
    let cursor: string | undefined = source.operation.containerId;
    const seen = new Set<string>();
    while (cursor !== undefined && !rootContainers.has(cursor) && !live.has(cursor)) {
      if (seen.has(cursor)) break;
      seen.add(cursor);
      const creator = operations.get(cursor);
      if (
        creator?.operation.type !== "containerCreate" ||
        creator.group.id !== source.group.id ||
        creator.ordinal >= source.ordinal
      ) {
        semanticFailure(
          "targetNotLive",
          `${source.operation.id} targets containerId ${source.operation.containerId} that is not live in its author view`,
        );
      }
      cursor = ownership.get(cursor);
    }
    // Shadowed by the owner validation: a chain that reaches no root needs a link whose owner
    // operation is itself unpublished, and that link settles as ownerInvalid first. Probed with a
    // container published only inside a second container that is published nowhere.
    if (cursor === undefined) {
      semanticFailure(
        "targetNotLive",
        `${source.operation.id} targets containerId ${source.operation.containerId} without a live ownership root`,
      );
    }
  };
  const materializedAtGroupStart = new Map<string, ReadonlySet<string>>();
  const requireLiveStructuralIdentity = (
    source: LocatedProtocolOperation,
    containerId: string,
    id: string,
    kind: "sequence" | "tree",
    creation: "sequenceInsert" | "treeInsert",
  ): void => {
    const creator = operations.get(id);
    if (
      creator?.operation.type === creation &&
      creator.group.id === source.group.id &&
      creator.ordinal < source.ordinal
    ) {
      return;
    }
    const key = `${source.group.id}\u0000${containerId}\u0000${kind}`;
    let materialized = materializedAtGroupStart.get(key);
    if (materialized === undefined) {
      const view = authorView({ ...source, ordinal: 0 });
      const scoped = view.filter(
        ({ operation }) => "containerId" in operation && operation.containerId === containerId,
      );
      materialized = materializedOwnerOperations(kind, scoped);
      materializedAtGroupStart.set(key, materialized);
    }
    if (!materialized.has(id)) {
      semanticFailure(
        "structuralIdentityNotLive",
        `${source.operation.id} targets ${kind} identity ${id} that is not live in its author view`,
      );
    }
  };
  const resolvedTreeParents = (
    scoped: readonly LocatedProtocolOperation[],
  ): ReadonlyMap<string, string | null> => {
    type Placement = LocatedProtocolOperation & {
      operation: Extract<Operation, { type: "treeInsert" | "treeMove" }>;
    };
    const nodes = new Set(
      scoped.flatMap(({ operation }) =>
        operation.type === "treeInsert" ? [operation.nodeId] : [],
      ),
    );
    const candidates = new Map<string, Placement[]>();
    for (const item of scoped) {
      if (
        (item.operation.type !== "treeInsert" && item.operation.type !== "treeMove") ||
        !nodes.has(item.operation.nodeId)
      ) {
        continue;
      }
      const bucket = candidates.get(item.operation.nodeId) ?? [];
      bucket.push(item as Placement);
      bucket.sort((left, right) =>
        compareProtocolPriority(locatedPriority(right), locatedPriority(left)),
      );
      candidates.set(item.operation.nodeId, bucket);
    }
    const selectedIndex = new Map([...nodes].map((nodeId) => [nodeId, 0]));
    const selected = (nodeId: string): Placement | undefined =>
      candidates.get(nodeId)?.[selectedIndex.get(nodeId) ?? 0];
    while (true) {
      let cycle: string[] | undefined;
      for (const start of nodes) {
        const path: string[] = [];
        const positions = new Map<string, number>();
        let cursor: string | null = start;
        while (cursor !== null && nodes.has(cursor)) {
          const position = positions.get(cursor);
          if (position !== undefined) {
            cycle = path.slice(position);
            break;
          }
          positions.set(cursor, path.length);
          path.push(cursor);
          cursor = selected(cursor)?.operation.parentNodeId ?? null;
        }
        if (cycle !== undefined) break;
      }
      if (cycle === undefined) break;
      const loser = cycle
        .map((nodeId) => ({ nodeId, placement: selected(nodeId)! }))
        .reduce((left, right) =>
          compareProtocolPriority(
            locatedPriority(left.placement),
            locatedPriority(right.placement),
          ) <= 0
            ? left
            : right,
        );
      selectedIndex.set(loser.nodeId, (selectedIndex.get(loser.nodeId) ?? 0) + 1);
    }
    return new Map(
      [...nodes].map((nodeId) => [nodeId, selected(nodeId)?.operation.parentNodeId ?? null]),
    );
  };
  const requireAuthorTreeAcyclic = (group: Group): void => {
    const changedContainers = new Set(
      group.operations.flatMap((operation) =>
        operation.type === "treeInsert" || operation.type === "treeMove"
          ? [operation.containerId]
          : [],
      ),
    );
    const first = group.operations[0];
    if (first === undefined) return;
    const prior = authorView({ group, ordinal: 0, operation: first });
    for (const containerId of changedContainers) {
      const scoped = prior.filter(
        ({ operation }) => "containerId" in operation && operation.containerId === containerId,
      );
      const parents = new Map(resolvedTreeParents(scoped));
      for (const operation of group.operations) {
        if (
          (operation.type === "treeInsert" || operation.type === "treeMove") &&
          operation.containerId === containerId
        ) {
          parents.set(operation.nodeId, operation.parentNodeId);
        }
      }
      for (const start of parents.keys()) {
        const seen = new Set<string>();
        let cursor: string | null = start;
        while (cursor !== null && parents.has(cursor)) {
          if (seen.has(cursor)) {
            semanticFailure(
              "authorTreeCycle",
              `group ${group.id} creates a causally known tree cycle`,
            );
          }
          seen.add(cursor);
          cursor = parents.get(cursor) ?? null;
        }
      }
    }
  };

  for (const group of scenario.groups) {
    group.operations.forEach((operation, ordinal) => {
      const source = { group, ordinal, operation };
      if ("containerId" in operation) {
        containerReference(source, operation.containerId, "target containerId");
        requireLiveTarget(source);
      }
      switch (operation.type) {
        case "registerAssign":
        case "setAdd":
        case "mapAssign":
        case "sequenceInsert":
        case "treeInsert":
          valueReferences(source, operation.value);
          break;
        case "setRetract":
        case "mapRetract":
          break;
        case "sequenceMove":
        case "sequenceRetract": {
          const groupId = reference(source, operation.elementId, "sequence elementId");
          sameContainer(source, groupId, "sequence elementId");
          if (groupId.operation.type !== "sequenceInsert") {
            semanticFailure(
              "referenceKindMismatch",
              `${operation.id} elementId is not a sequence insertion`,
            );
          }
          requireLiveStructuralIdentity(
            source,
            operation.containerId,
            operation.elementId,
            "sequence",
            "sequenceInsert",
          );
          break;
        }
        case "textInsert":
          if (operation.afterScalarId !== null) scalar(source, operation.afterScalarId);
          break;
        case "textMarkAssign":
          valueReferences(source, operation.value);
          for (const id of operation.scalarIds) scalar(source, id);
          requireContiguousTextMarkRange(source);
          break;
        case "textRetract":
          for (const id of operation.scalarIds) scalar(source, id);
          break;
        case "textMarkRetract":
          for (const id of operation.scalarIds) scalar(source, id);
          requireContiguousTextMarkRange(source);
          break;
        case "treeMove": {
          const nodeId = reference(source, operation.nodeId, "tree nodeId");
          sameContainer(source, nodeId, "tree nodeId");
          if (nodeId.operation.type !== "treeInsert") {
            semanticFailure(
              "referenceKindMismatch",
              `${operation.id} nodeId is not a tree insertion`,
            );
          }
          requireLiveStructuralIdentity(
            source,
            operation.containerId,
            operation.nodeId,
            "tree",
            "treeInsert",
          );
          break;
        }
        case "treeRetract": {
          const nodeId = reference(source, operation.nodeId, "tree nodeId");
          sameContainer(source, nodeId, "tree nodeId");
          if (nodeId.operation.type !== "treeInsert") {
            semanticFailure(
              "referenceKindMismatch",
              `${operation.id} nodeId is not a tree insertion`,
            );
          }
          requireLiveStructuralIdentity(
            source,
            operation.containerId,
            operation.nodeId,
            "tree",
            "treeInsert",
          );
          break;
        }
        default:
          break;
      }
      if (
        (operation.type === "treeInsert" || operation.type === "treeMove") &&
        operation.parentNodeId !== null
      ) {
        const parentNodeId = reference(source, operation.parentNodeId, "tree parentNodeId");
        sameContainer(source, parentNodeId, "tree parentNodeId");
        if (parentNodeId.operation.type !== "treeInsert") {
          semanticFailure(
            "referenceKindMismatch",
            `${operation.id} parentNodeId is not a tree insertion`,
          );
        }
        requireLiveStructuralIdentity(
          source,
          operation.containerId,
          operation.parentNodeId,
          "tree",
          "treeInsert",
        );
      }
      if (
        (operation.type === "sequenceInsert" || operation.type === "sequenceMove") &&
        operation.afterPositionId !== null
      ) {
        const anchor = reference(source, operation.afterPositionId, "sequence placement");
        sameContainer(source, anchor, "sequence placement");
        if (
          anchor.operation.type !== "sequenceInsert" &&
          anchor.operation.type !== "sequenceMove"
        ) {
          semanticFailure(
            "referenceKindMismatch",
            `${operation.id} anchor is not a sequence placement`,
          );
        }
      }
      if (
        (operation.type === "treeInsert" || operation.type === "treeMove") &&
        operation.afterPositionId !== null
      ) {
        const anchor = reference(source, operation.afterPositionId, "tree placement");
        sameContainer(source, anchor, "tree placement");
        if (anchor.operation.type !== "treeInsert" && anchor.operation.type !== "treeMove") {
          semanticFailure(
            "referenceKindMismatch",
            `${operation.id} anchor is not a tree placement`,
          );
        }
        if (anchor.operation.parentNodeId !== operation.parentNodeId) {
          semanticFailure(
            "crossContainerReference",
            `${operation.id} anchor belongs to a different tree parentNodeId`,
          );
        }
      }
    });
    requireAuthorTreeAcyclic(group);
  }
}
