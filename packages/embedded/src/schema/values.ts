import { EmbeddedDefinitionError } from "../lib/error";
import { v } from "convex/values";
import type {
  GenericValidator,
  PropertyValidators,
  VArray,
  VFloat64,
  VObject,
  VString,
  Value,
} from "convex/values";

import type { Shape } from "../merge/shape";
import { mapOf, nestedShape } from "./shape";
import {
  fieldMeta,
  type EmbeddedAnnotatedValidator,
  type EmbeddedFieldMeta,
  validatorJson,
} from "./meta";

/**
 * A Convex validator annotated as a collaborative field and its declared merge kind.
 *
 * @typeParam Value The underlying Convex validator.
 * @remarks Use the {@link e} helpers to create these annotations instead of constructing them.
 */
export type EmbeddedValue<Value extends GenericValidator> = EmbeddedAnnotatedValidator<Value>;

// `optional()` and Convex's undeclared `asOptional` (what `v.optional` calls, and which calls
// `optional()`) both build the optional copy; the wrapper re-stamps it through the original
// `optional` so the annotation survives either spelling.
function annotate<T extends GenericValidator>(
  validator: T,
  meta: EmbeddedFieldMeta,
): EmbeddedAnnotatedValidator<T> {
  if (fieldMeta.decode(validator) !== undefined) {
    throw new EmbeddedDefinitionError("embedded field annotations cannot be combined");
  }
  const base: unknown = Reflect.get(validator, "optional");
  if (typeof base !== "function") throw new EmbeddedDefinitionError("validator has no optional");
  const optional = () => annotate(base.call(validator), meta);
  Object.defineProperty(validator, "asOptional", { value: optional });
  Object.defineProperty(validator, "optional", { value: optional });
  Object.freeze(meta);
  return fieldMeta.write(validator, meta);
}

const markValidator = v.object({
  from: v.number(),
  to: v.number(),
  key: v.string(),
  value: v.any(),
});

/** A rich text's value: its characters, and each mark over a run of them. */
export type RichText = {
  text: string;
  marks: { from: number; to: number; key: string; value: Value }[];
};

/**
 * Creates a replicated collaborative text-field validator. With `{ marks: true }` it is a rich
 * text nested in a document, read and written as `{ text, marks }`, each mark a `key` and
 * `value` over the characters `from` up to `to`.
 */
type RichValidator = VObject<
  RichText,
  { text: VString; marks: VArray<RichText["marks"], typeof markValidator> }
>;

function text(): EmbeddedValue<VString>;
function text(options: { marks: true }): EmbeddedValue<RichValidator>;
function text(options?: { marks: true }): EmbeddedValue<VString> | EmbeddedValue<RichValidator> {
  if (options?.marks === true)
    return annotate(v.object({ text: v.string(), marks: v.array(markValidator) }), {
      merge: { kind: "text", marks: true },
    });
  return annotate(v.string(), { merge: { kind: "text" } });
}

/** Creates a replicated collaborative counter-field validator. */
function count(): EmbeddedValue<VFloat64> {
  return annotate(v.number(), { merge: { kind: "count" } });
}

/**
 * Creates a replicated collaborative document-field validator.
 *
 * @typeParam T The validator describing the materialized document projection.
 * @param projection The document projection validator.
 */
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
): EmbeddedValue<T> {
  return annotate(projection, {
    merge: {
      kind: "doc" as const,
      projection: validatorJson(projection),
      shape: mapOf(projection),
    },
  });
}

/**
 * Creates a replicated collaborative set-field validator.
 *
 * @typeParam T The validator for each set member.
 * @param member The member validator.
 */
function set<T extends GenericValidator & { isOptional: "required" }>(
  member: T,
): EmbeddedValue<VArray<T["type"][], T>> {
  return annotate(v.array(member), {
    merge: { kind: "set", member: validatorJson(member) },
  });
}

/** Marks a validator with the nested kind it declares, its optional copy marked too. */
function nest<T extends GenericValidator>(validator: T, shape: Shape): T {
  const base: unknown = Reflect.get(validator, "optional");
  if (typeof base !== "function") throw new EmbeddedDefinitionError("validator has no optional");
  const optional = () => nest(base.call(validator), shape);
  Object.defineProperty(validator, "asOptional", { value: optional });
  Object.defineProperty(validator, "optional", { value: optional });
  return nestedShape.write<T>(validator, shape);
}

/**
 * A list nested in a document: an array of objects, each carrying its engine identity as `_id`,
 * or of plain values (ids of rows, say), each its own identity. An item written without one is
 * new, one missing is removed, and a reorder is a move.
 *
 * @param item The item validator, an object.
 */
function list<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  item: T,
): VArray<(T["type"] & { _id?: string })[], GenericValidator>;
function list<T extends GenericValidator & { isOptional: "required" }>(
  item: T,
): VArray<T["type"][], T>;
function list(item: GenericValidator): VArray<unknown[], GenericValidator> {
  if (item.kind !== "object")
    return nest(
      v.array(item),
      Object.freeze({ kind: "list" as const, item: { kind: "value" as const } }),
    );
  const validator = v.array(v.object({ ...item.fields, _id: v.optional(v.string()) }));
  return nest(validator, Object.freeze({ kind: "list", item: mapOf(item) }));
}

/**
 * A tree nested in a document: an array of objects, each carrying `_id` and its `children`,
 * nested the same way. A node that changes parent or place among its siblings is a move.
 *
 * @param node The node validator, an object.
 */
function tree<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  node: T,
): VArray<(T["type"] & { _id?: string; children: unknown[] })[], GenericValidator> {
  const validator = v.array(
    v.object({ ...node.fields, _id: v.optional(v.string()), children: v.array(v.any()) }),
  );
  return nest(validator, Object.freeze({ kind: "tree", item: mapOf(node) }));
}

/**
 * A cell nested in a document: one value, replaced whole by a write, whose concurrent writes
 * are kept as a conflict rather than merged. It marks the validator it is given.
 *
 * @param value The value validator.
 */
function cell<T extends GenericValidator>(value: T): T {
  return nest(value, Object.freeze({ kind: "cell" }));
}

/**
 * Embedded field validators for schema definitions.
 *
 * @remarks Each helper records the field's declared merge kind alongside the underlying Convex
 * validator.
 * @example
 * ```ts
 * import { v } from "convex/values";
 *
 * const schema = defineEmbeddedSchema({
 *   documents: replicatedTable({ body: e.text(), title: v.string() }),
 * });
 * ```
 */
export const e = Object.freeze({ cell, count, doc, list, set, text, tree });
