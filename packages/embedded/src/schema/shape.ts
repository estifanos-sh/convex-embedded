import type { GenericValidator } from "convex/values";

import { decodeShape, type Shape } from "../merge/shape";
import { Annotated, fieldMeta } from "./meta";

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

/** A document field's shape as its table declares it: every key plain when it declares none. */
export function documentShape(
  def: { readonly mergeFields?: readonly { readonly field: string; readonly shape?: unknown }[] },
  field: string,
): Extract<Shape, { kind: "map" }> {
  const declared = def.mergeFields?.find((candidate) => candidate.field === field)?.shape;
  return decodeShape(declared) ?? Object.freeze({ kind: "map", keys: {} });
}
