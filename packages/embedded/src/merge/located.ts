import { compareBytes } from "./identity.js";
import type { Located, MergeScalar, Operation, OperationOf, Priority } from "./model.js";

const encoder = new TextEncoder();

export const comparePriority = (left: Priority, right: Priority): number => {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  const actor = compareBytes(encoder.encode(left[1]), encoder.encode(right[1]));
  if (actor !== 0) return actor;
  if (left[2] !== right[2]) return left[2] < right[2] ? -1 : 1;
  return left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0;
};

export const byBytes = (left: string, right: string): number =>
  compareBytes(encoder.encode(left), encoder.encode(right));

export const ordinal = (operation: Operation): bigint =>
  BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1));

export const maxByPriority = <T extends Located>(items: readonly T[]): T | undefined =>
  items.reduce<T | undefined>(
    (best, item) =>
      best === undefined || comparePriority(best.priority, item.priority) < 0 ? item : best,
    undefined,
  );

/** The map assignments among `operations`, narrowed so a caller can read their keys. */
export const mapAssigns = (operations: readonly Located[]): Located<OperationOf<"mapAssign">>[] =>
  operations.flatMap((item) =>
    item.operation.type === "mapAssign" ? [{ ...item, operation: item.operation }] : [],
  );

export const scoped = (operations: readonly Located[], containerId: string): Located[] =>
  operations.filter(
    ({ operation }) => "containerId" in operation && operation.containerId === containerId,
  );

/** The diagnostic rendering used to compare scalars; equality is by these bytes, not by reference. */
export const scalarKey = (value: MergeScalar): string => {
  switch (value.type) {
    case "null":
      return "null";
    case "boolean":
    case "string":
      return `${value.type}:${String(value.value)}`;
    case "integer":
      return `integer:${value.value}`;
    case "float":
      return `float:${value.bits}`;
    case "bytes":
      return `bytes:${value.base64}`;
    case "container":
      return `container:${value.containerId}`;
    case "array":
      return `array:[${value.items.map(scalarKey).join(",")}]`;
    case "object":
      return `object:{${value.entries.map((e) => `${e.key}=${scalarKey(e.value)}`).join(",")}}`;
  }
};

export type Coverage = ReadonlyMap<string, ReadonlySet<string>>;

export const retractedIds = (operations: readonly Located[], coverage: Coverage): Set<string> => {
  const retracted = new Set<string>();
  for (const { operation } of operations) {
    if (operation.type === "setRetract" || operation.type === "mapRetract") {
      for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
    }
  }
  return retracted;
};

const valueReferencesAreActive = (value: MergeScalar, active: ReadonlySet<string>): boolean => {
  if (value.type === "container") return active.has(value.containerId);
  if (value.type === "array") return value.items.every((i) => valueReferencesAreActive(i, active));
  if (value.type === "object") {
    return value.entries.every((e) => valueReferencesAreActive(e.value, active));
  }
  return true;
};

export const referencesAreActive = (operation: Operation, active: ReadonlySet<string>): boolean => {
  if ("containerId" in operation && !active.has(operation.containerId)) return false;
  return "value" in operation ? valueReferencesAreActive(operation.value, active) : true;
};
