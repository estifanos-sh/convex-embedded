import type { GenericValidator } from "convex/values";

import { fieldMeta } from "./meta";

/**
 * How a document's value is written, key by key: a plain value is replaced whole, and a nested
 * kind is the container its law diffs. A list or tree item is a map, keyed as its object is.
 */
export type Shape =
  | { readonly kind: "value" }
  | { readonly kind: "text" | "rich" | "count" | "set" }
  | Container;

/** A shape that holds nested kinds: what `e.object`, `e.list` and `e.tree` declare. */
export type Container =
  | { readonly kind: "map"; readonly keys: Readonly<Record<string, Shape>> }
  | {
      readonly kind: "list";
      readonly item: Extract<Shape, { kind: "map" }> | Extract<Shape, { kind: "value" }>;
    }
  | { readonly kind: "tree"; readonly item: Extract<Shape, { kind: "map" }> };

/** A container shape as its metadata carries it, or `undefined` when it holds none. */
export function decodeShape(value: unknown): Container | undefined {
  if (typeof value !== "object" || value === null || !("kind" in value)) return undefined;
  if (value.kind === "map")
    return "keys" in value && typeof value.keys === "object" && value.keys !== null
      ? // Written by `mapOf` and carried as plain JSON: a map whose keys are shapes.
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

/** The shape a validator declares: its nested kinds, or a plain value replaced whole. */
export function shapeOf(validator: GenericValidator): Shape {
  const merge = fieldMeta.decode(validator)?.merge;
  if (merge !== undefined)
    return "shape" in merge ? merge.shape : Object.freeze({ kind: merge.kind });
  if (validator.kind !== "object") return VALUE;
  const map = mapOf(validator);
  return Object.values(map.keys).some((shape) => shape.kind !== "value") ? map : VALUE;
}

/** An object validator's keys as a map shape, each key's own shape. */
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
