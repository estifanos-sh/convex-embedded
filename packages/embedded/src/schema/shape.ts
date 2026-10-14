import type { GenericValidator } from "convex/values";

import { Annotated, fieldMeta } from "./meta";

/**
 * How a document's value is written, key by key: a plain value is replaced whole, and a nested
 * kind is the container its law diffs. A list or tree item is a map, keyed as its object is.
 */
export type Shape =
  | { readonly kind: "value" }
  | { readonly kind: "text"; readonly marks?: true }
  | { readonly kind: "count" | "set" | "cell" }
  | { readonly kind: "map"; readonly keys: Readonly<Record<string, Shape>> }
  | {
      readonly kind: "list";
      readonly item: Extract<Shape, { kind: "map" }> | Extract<Shape, { kind: "value" }>;
    }
  | { readonly kind: "tree"; readonly item: Extract<Shape, { kind: "map" }> };

/** A document shape as its metadata carries it, or `undefined` when it holds none. */
export function decodeShape(value: unknown): Extract<Shape, { kind: "map" }> | undefined {
  if (typeof value !== "object" || value === null || !("kind" in value) || !("keys" in value))
    return undefined;
  const { kind, keys } = value;
  if (kind !== "map" || typeof keys !== "object" || keys === null) return undefined;
  // Written by `mapOf` and carried as plain JSON: a map whose keys are shapes.
  return { kind, keys: keys as Readonly<Record<string, Shape>> };
}

/** The nested kind a validator declares inside a document, when an `e.*` helper marked it. */
export const nestedShape = new Annotated<Shape>("convex-embedded:nested");

const VALUE: Shape = Object.freeze({ kind: "value" });

/** The shape a validator declares: its nested kinds, or a plain value replaced whole. */
export function shapeOf(validator: GenericValidator): Shape {
  const nested = nestedShape.decode(validator);
  if (nested !== undefined) return nested;
  const merge = fieldMeta.decode(validator);
  if (merge !== undefined) {
    const meta = merge.merge;
    if (meta.kind === "text")
      return Object.freeze(meta.marks === true ? { kind: "text", marks: true } : { kind: "text" });
    if (meta.kind === "count" || meta.kind === "set") return Object.freeze({ kind: meta.kind });
  }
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
