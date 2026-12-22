/** {@link Composed} */
import type { Value } from "convex/values";

import type { Path, Step } from "./op";
import { valueField, valueObject } from "./values";
import type { Unwritten, Composed } from "../../../../docs/spec/fields/kinds.yaml";
import type { Removed } from "../../../../docs/spec/fields/log.yaml";
import type { Assigned, Holds } from "../../../../docs/spec/fields/merge.yaml";

export type Kind =
  | { readonly kind: "text" }
  | { readonly kind: "rich" }
  | { readonly kind: "list"; readonly item: Kind }
  | { readonly kind: "tree"; readonly item: Kind }
  | { readonly kind: "map"; readonly fields: readonly (readonly [string, Kind])[] }
  | { readonly kind: "set" }
  | { readonly kind: "count" }
  | { readonly kind: "cell" }
  | { readonly kind: "value" };

const PRESENCE = "$presence";

/** {@link Removed} */
export const PRESENCE_PATH: Path = [{ key: PRESENCE }];

export function atPresence(path: Path): boolean {
  const [step] = path;
  return path.length === 1 && step !== undefined && "key" in step && step.key === PRESENCE;
}

/** {@link Unwritten} */
export function emptyValue(kind: Kind): Value | undefined {
  switch (kind.kind) {
    case "text":
      return "";
    case "rich":
      return { marks: [], text: "" };
    case "list":
    case "tree":
    case "set":
      return [];
    case "map":
      return {};
    case "count":
      return 0;
    case "cell":
    case "value":
      return undefined;
  }
}

export function fieldKind(kind: Kind, key: string): Kind | undefined {
  return kind.kind === "map" ? kind.fields.find(([name]) => name === key)?.[1] : undefined;
}

export function containerCount(kind: Kind): number {
  if (kind.kind === "list" || kind.kind === "tree") return 1 + containerCount(kind.item);
  if (kind.kind === "map")
    return kind.fields.reduce((sum, [, nested]) => sum + containerCount(nested), 0);
  return 0;
}

/** {@link Assigned} */
export function unnamedValue(kind: Kind, value: Value | undefined): boolean {
  switch (kind.kind) {
    case "map": {
      const fields = valueObject(value);
      return (
        fields !== undefined &&
        kind.fields.some(([name, inner]) => unnamedValue(inner, fields[name]))
      );
    }
    case "list":
    case "tree":
      return (
        !plainKind(kind) &&
        Array.isArray(value) &&
        value.some((item) => valueField(item, "_id") === undefined || unnamedValue(kind.item, item))
      );
    default:
      return false;
  }
}

export function itemKind(kind: Kind): Kind | undefined {
  return kind.kind === "list" || kind.kind === "tree" ? kind.item : undefined;
}

function enteredKind(kind: Kind): boolean {
  switch (kind.kind) {
    case "count":
    case "set":
    case "cell":
      return true;
    case "map":
      return kind.fields.every(([, inner]) => enteredKind(inner));
    default:
      return false;
  }
}

/** {@link Holds} */
export function keyedItem(item: Kind): boolean {
  return (
    item.kind === "value" ||
    (item.kind === "map" &&
      item.fields.every(
        ([, inner]) => enteredKind(inner) || inner.kind === "text" || inner.kind === "rich",
      ))
  );
}

export function plainKind(kind: Kind | undefined): boolean {
  return kind?.kind === "list" && kind.item.kind === "value";
}

export function kindAt(kind: Kind, path: readonly Step[]): Kind | undefined {
  if (atPresence(path)) return { kind: "cell" };
  let at: Kind | undefined = kind;
  for (const step of path) {
    if (at === undefined) return undefined;
    at = "key" in step ? fieldKind(at, step.key) : itemKind(at);
  }
  return at;
}
