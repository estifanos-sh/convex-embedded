import limitsJson from "../../../../protocol/crdt/v1/limits.json";

import type { CanonicalValue, Group } from "../../src/conformance.js";

export type Enforcement = "codec" | "decoded-batch" | "decoded-group" | "engine-meter";
export type LimitRule = {
  maximum: number | string;
  unit: string;
  enforcedAt: Enforcement;
};
export type LimitsFile = {
  format: "convex-crdt-limits/v1";
  rejectionCode: "limitExceeded";
  limits: Record<string, LimitRule>;
  legacyOracleLimits?: {
    status: "nonnormative-readable-oracle-only";
    limits: Record<string, LimitRule>;
  };
};

export const limits = limitsJson as LimitsFile;
const utf8 = new TextEncoder();

export class LimitExceeded extends Error {
  readonly code = "limitExceeded" as const;

  constructor(
    readonly limit: string,
    readonly actual: number | string,
    readonly maximum: number | string,
  ) {
    super(`${limit} is ${actual}; maximum is ${maximum}`);
    this.name = "LimitExceeded";
  }
}

export function rule(name: string): LimitRule {
  const value = limits.limits[name] ?? limits.legacyOracleLimits?.limits[name];
  if (value === undefined) throw new Error(`limits.json is missing ${name}`);
  return value;
}

export function numberMaximum(name: string): number {
  const maximum = rule(name).maximum;
  if (typeof maximum !== "number") throw new Error(`${name} is not a numeric limit`);
  return maximum;
}

export function bigintMaximum(name: string): bigint {
  const maximum = rule(name).maximum;
  if (typeof maximum !== "string") throw new Error(`${name} is not an integer-string limit`);
  return BigInt(maximum);
}

export function enforceNumber(name: string, actual: number): void {
  const maximum = numberMaximum(name);
  if (actual > maximum) throw new LimitExceeded(name, actual, maximum);
}

export function enforceUnsigned(name: string, actual: string): void {
  const maximum = bigintMaximum(name);
  const parsed = BigInt(actual);
  if (parsed < 0n || parsed > maximum) {
    throw new LimitExceeded(name, actual, maximum.toString());
  }
}

export type GroupMetrics = {
  authoredContentBytes: number;
  canonicalValueNodes: number;
  referencedIds: number;
  textScalars: number;
};

function decodedBytes(base64: string): number {
  return atob(base64).length;
}

function decimalDigits(value: string): number {
  return value.startsWith("-") ? value.length - 1 : value.length;
}

function integerMagnitudeBytes(value: string): number {
  const magnitude = value.startsWith("-") ? -BigInt(value) : BigInt(value);
  if (magnitude === 0n) return 0;
  return Math.ceil(magnitude.toString(2).length / 8);
}

function scalarLength(value: string): number {
  let length = 0;
  for (const _scalar of value) length += 1;
  return length;
}

export function measureGroup(group: Group): GroupMetrics {
  enforceNumber("operationsPerGroup", group.operations.length);
  enforceNumber("dependencyGroupIdsPerGroup", group.dependencyGroupIds.length);
  enforceNumber("actorUtf8Bytes", utf8.encode(group.actorId).byteLength);
  enforceUnsigned("counter", group.counter);
  enforceUnsigned("epoch", group.epoch);

  const metrics: GroupMetrics = {
    authoredContentBytes: 0,
    canonicalValueNodes: 0,
    referencedIds: 0,
    textScalars: 0,
  };
  const touched = new Set<string>();

  const variable = (value: string): void => {
    metrics.authoredContentBytes += utf8.encode(value).byteLength;
  };
  const identifier = (value: string): void => {
    enforceNumber("identifierUtf8Bytes", utf8.encode(value).byteLength);
    variable(value);
  };
  const key = (value: string): void => {
    enforceNumber("mapAndObjectKeyUtf8Bytes", utf8.encode(value).byteLength);
    variable(value);
  };
  const integer = (value: string): void => {
    enforceNumber("integerDecimalDigits", decimalDigits(value));
    enforceNumber("integerMagnitudeBytes", integerMagnitudeBytes(value));
    variable(value);
  };
  const references = (values: readonly string[]): void => {
    enforceNumber("referencedIdsPerOperation", values.length);
    metrics.referencedIds += values.length;
    for (const value of values) identifier(value);
  };
  const canonicalValue = (value: CanonicalValue, depth: number): void => {
    metrics.canonicalValueNodes += 1;
    switch (value.type) {
      case "null":
        return;
      case "boolean":
        metrics.authoredContentBytes += 1;
        return;
      case "string":
        variable(value.value);
        return;
      case "integer":
        integer(value.value);
        return;
      case "float":
        metrics.authoredContentBytes += 8;
        return;
      case "bytes": {
        const bytes = decodedBytes(value.base64);
        enforceNumber("decodedByteStringBytesPerLeaf", bytes);
        metrics.authoredContentBytes += bytes;
        return;
      }
      case "container":
        identifier(value.containerId);
        return;
      case "array": {
        const nestedDepth = depth + 1;
        enforceNumber("valueNesting", nestedDepth);
        enforceNumber("arrayItems", value.items.length);
        for (const item of value.items) canonicalValue(item, nestedDepth);
        return;
      }
      case "object": {
        const nestedDepth = depth + 1;
        enforceNumber("valueNesting", nestedDepth);
        enforceNumber("objectEntries", value.entries.length);
        for (const entry of value.entries) {
          key(entry.key);
          canonicalValue(entry.value, nestedDepth);
        }
      }
    }
  };

  identifier(group.id);
  variable(group.counter);
  variable(group.epoch);
  variable(group.actorId);
  for (const dependency of group.dependencyGroupIds) identifier(dependency);

  for (const operation of group.operations) {
    identifier(operation.id);
    if ("containerId" in operation) {
      identifier(operation.containerId);
      touched.add(operation.containerId);
    }
    switch (operation.type) {
      case "containerCreate":
        touched.add(operation.id);
        identifier(operation.owner.operationId);
        enforceNumber("valueNesting", operation.owner.path.length);
        for (const segment of operation.owner.path) {
          if ("key" in segment) key(segment.key);
          else integer(segment.index);
        }
        break;
      case "registerAssign":
      case "setAdd":
        canonicalValue(operation.value, 0);
        break;
      case "countAdd":
        integer(operation.delta);
        break;
      case "setRetract":
        canonicalValue(operation.value, 0);
        break;
      case "mapAssign":
        key(operation.key);
        canonicalValue(operation.value, 0);
        break;
      case "mapRetract":
        key(operation.key);
        break;
      case "sequenceInsert":
        identifier(operation.elementId);
        if (operation.afterPositionId !== null) identifier(operation.afterPositionId);
        canonicalValue(operation.value, 0);
        break;
      case "sequenceMove":
        identifier(operation.elementId);
        if (operation.afterPositionId !== null) identifier(operation.afterPositionId);
        break;
      case "sequenceRetract":
        identifier(operation.elementId);
        break;
      case "textInsert": {
        if (operation.afterScalarId !== null) identifier(operation.afterScalarId);
        const scalars = scalarLength(operation.text);
        enforceNumber("textScalarsPerOperation", scalars);
        metrics.textScalars += scalars;
        variable(operation.text);
        break;
      }
      case "textRetract":
        references(operation.scalarIds);
        break;
      case "textMarkAssign":
        references(operation.scalarIds);
        key(operation.key);
        canonicalValue(operation.value, 0);
        break;
      case "textMarkRetract":
        references(operation.scalarIds);
        key(operation.key);
        break;
      case "treeInsert":
        identifier(operation.nodeId);
        if (operation.parentNodeId !== null) identifier(operation.parentNodeId);
        if (operation.afterPositionId !== null) identifier(operation.afterPositionId);
        canonicalValue(operation.value, 0);
        break;
      case "treeMove":
        identifier(operation.nodeId);
        if (operation.parentNodeId !== null) identifier(operation.parentNodeId);
        if (operation.afterPositionId !== null) identifier(operation.afterPositionId);
        break;
      case "treeRetract":
        identifier(operation.nodeId);
        break;
      case "groupVisibilityAssign":
        identifier(operation.groupId);
        break;
    }
  }

  enforceNumber("containersTouchedPerGroup", touched.size);
  enforceNumber("canonicalValueNodesPerGroup", metrics.canonicalValueNodes);
  enforceNumber("decodedAuthoredContentBytesPerGroup", metrics.authoredContentBytes);
  enforceNumber("textScalarsPerGroup", metrics.textScalars);
  enforceNumber("referencedIdsPerGroup", metrics.referencedIds);
  return metrics;
}
