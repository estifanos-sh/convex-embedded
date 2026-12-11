import type { GenericValidator } from "convex/values";

import { fieldMeta } from "./meta";
import type { Composed } from "../../../../docs/spec/fields/kinds.yaml";
import type { Kinds } from "../../../../docs/spec/runtime/schema.yaml";

/** {@link Kinds} {@link Composed} */
export type Shape =
  | { readonly kind: "value" }
  | { readonly kind: "text" | "rich" | "count" | "set" }
  | Container;

/** {@link Composed} */
export type Container =
  | { readonly kind: "map"; readonly keys: Readonly<Record<string, Shape>> }
  | {
      readonly kind: "list";
      readonly item: Extract<Shape, { kind: "map" }> | Extract<Shape, { kind: "value" }>;
    }
  | { readonly kind: "tree"; readonly item: Extract<Shape, { kind: "map" }> };

/** {@link Composed} */
export function decodeShape(value: unknown): Container | undefined {
  if (typeof value !== "object" || value === null || !("kind" in value)) return undefined;
  if (value.kind === "map")
    return "keys" in value && typeof value.keys === "object" && value.keys !== null
      ? // docs/spec/runtime/schema.yaml, Exported
        { kind: "map", keys: value.keys as Readonly<Record<string, Shape>> }
      : undefined;
  if (!("item" in value)) return undefined;
  const item = decodeShape(value.item);
  if (value.kind === "tree") return item?.kind === "map" ? { kind: "tree", item } : undefined;
  if (value.kind !== "list") return undefined;
  if (item?.kind === "map") return { kind: "list", item };
  const plain = value.item;
  return typeof plain === "object" && plain !== null && "kind" in plain && plain.kind === "value"
    ? { kind: "list", item: { kind: "value" } }
    : undefined;
}

const VALUE: Shape = Object.freeze({ kind: "value" });

/** {@link Composed} */
export function shapeOf(validator: GenericValidator): Shape {
  const merge = fieldMeta.decode(validator)?.merge;
  if (merge !== undefined)
    return "shape" in merge ? merge.shape : Object.freeze({ kind: merge.kind });
  if (validator.kind !== "object") return VALUE;
  const map = mapOf(validator);
  return Object.values(map.keys).some((shape) => shape.kind !== "value") ? map : VALUE;
}

/** {@link Composed} */
export function mapOf(validator: GenericValidator): Extract<Shape, { kind: "map" }> {
  const fields: Readonly<Record<string, GenericValidator>> =
    validator.kind === "object" ? validator.fields : {};
  return Object.freeze({
    kind: "map",
    keys: Object.freeze(
      Object.fromEntries(Object.entries(fields).map(([key, field]) => [key, shapeOf(field)])),
    ),
  });
}
