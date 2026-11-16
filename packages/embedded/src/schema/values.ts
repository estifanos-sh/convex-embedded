import { EmbeddedDefinitionError } from "../lib/error";
import { v } from "convex/values";
import type {
  GenericValidator,
  ObjectType,
  PropertyValidators,
  VArray,
  VFloat64,
  VObject,
  VString,
  Value,
} from "convex/values";

import { mapOf, type Shape } from "./shape";
import { convexValidator } from "./table";
import {
  fieldMeta,
  type EmbeddedAnnotatedValidator,
  type EmbeddedFieldMeta,
  encodeValidator,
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

type RichValidator = VObject<
  RichText,
  { text: VString; marks: VArray<RichText["marks"], typeof markValidator> }
>;

/**
 * A collaborative text: a string whose concurrent writes merge as character inserts and
 * removals. A mutation writes the whole string; the engine diffs it against the field as the
 * mutation found it. See `/features/collaborative-fields`.
 */
function text(): EmbeddedValue<VString> {
  return annotate(v.string(), { merge: { kind: "text" } });
}

/**
 * A collaborative rich text: a text read and written as `{ text, marks }`, each mark a `key` and
 * `value` over the characters `from` up to `to`. An insert seeds the characters alone, so its
 * `marks` are `[]` (any mark is `EMBEDDED_INVALID_ARGUMENT`; mark it in a later mutation). See
 * `/features/collaborative-fields`.
 */
function rich(): EmbeddedValue<RichValidator> {
  return annotate(v.object({ text: v.string(), marks: v.array(markValidator) }), {
    merge: { kind: "rich" },
  });
}

/**
 * A collaborative counter: an integer whose concurrent writes merge by adding each write's
 * difference from the value the mutation found.
 */
function count(): EmbeddedValue<VFloat64> {
  return annotate(v.number(), { merge: { kind: "count" } });
}

/**
 * A collaborative object: an object whose concurrent writes merge key by key, where a key
 * declared with an `e.*` kind merges by that kind and every other key is replaced whole. Its value
 * is `{}` until a first write, so its fields must accept an empty object.
 *
 * @param fields The object's field validators, as `v.object` takes them, or a `v.object(...)`.
 */
function object<Fields extends PropertyValidators>(
  fields: Fields,
): EmbeddedValue<VObject<ObjectType<Fields>, Fields>>;
function object<T extends VObject<Record<string, unknown>, PropertyValidators, "required">>(
  fields: T,
): EmbeddedValue<T>;
function object(
  fields: PropertyValidators | VObject<Record<string, unknown>, PropertyValidators, "required">,
): EmbeddedValue<VObject<Record<string, unknown>, PropertyValidators, "required">> {
  const validator = convexValidator(fields) ? fields : v.object(fields);
  return annotate(validator, {
    merge: { kind: "object", validator: encodeValidator(validator), shape: mapOf(validator) },
  });
}

/**
 * A collaborative set: an array, in Convex's value order, whose concurrent writes merge as
 * members added and removed. A member its validator refuses is `EMBEDDED_INVALID_ARGUMENT`.
 *
 * @typeParam T The validator for each set member.
 * @param member The member validator.
 */
function set<T extends GenericValidator & { isOptional: "required" }>(
  member: T,
): EmbeddedValue<VArray<T["type"][], T>> {
  return annotate(v.array(member), {
    merge: { kind: "set", member: encodeValidator(member) },
  });
}

/**
 * A collaborative list: an array of objects, each carrying its engine identity as `_id`, or of
 * plain values (ids of rows, say), each its own identity. An item written without one is new, one
 * missing is removed, and a reorder is a move; an `_id` the field does not hold is
 * `EMBEDDED_INVALID_ARGUMENT`.
 *
 * @param item The item validator.
 */
function list<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  item: T,
): EmbeddedValue<VArray<(T["type"] & { _id?: string })[], GenericValidator>>;
function list<T extends GenericValidator & { isOptional: "required" }>(
  item: T,
): EmbeddedValue<VArray<T["type"][], T>>;
function list(item: GenericValidator): EmbeddedValue<VArray<unknown[], GenericValidator>> {
  const plain = item.kind !== "object";
  const validator = plain
    ? v.array(item)
    : v.array(v.object({ ...item.fields, _id: v.optional(v.string()) }));
  const shape: Shape = { kind: "list", item: plain ? { kind: "value" } : mapOf(item) };
  return annotate(validator, {
    merge: { kind: "list", validator: encodeValidator(validator), shape: Object.freeze(shape) },
  });
}

/**
 * A collaborative tree: an array of objects, each carrying `_id` and its `children`, nested the
 * same way. A node that changes parent or place among its siblings is a move.
 *
 * @param node The node validator, an object.
 */
function tree<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  node: T,
): EmbeddedValue<VArray<(T["type"] & { _id?: string; children: unknown[] })[], GenericValidator>> {
  const validator = v.array(
    v.object({ ...node.fields, _id: v.optional(v.string()), children: v.array(v.any()) }),
  );
  const shape: Shape = Object.freeze({ kind: "tree", item: mapOf(node) });
  return annotate(validator, {
    merge: { kind: "tree", validator: encodeValidator(validator), shape },
  });
}

/**
 * Collaborative field validators for `replicatedTable` fields: a field declared with one is
 * read and written as a plain value, and its kind decides how concurrent writes merge.
 *
 * @remarks Each helper records the field's declared merge kind alongside the underlying Convex
 * validator. Each is a top-level field of a replicated table (not of a union table or a
 * `localTable`), or a key of an `e.object`, a list item or a tree node. A write past a field's
 * bounds is refused `EMBEDDED_INADMISSIBLE` (`/features/collaborative-fields`).
 * @example
 * ```ts
 * import { v } from "convex/values";
 *
 * const schema = defineEmbeddedSchema({
 *   documents: replicatedTable({ body: e.text(), title: v.string() }),
 * });
 * ```
 */
export const e = Object.freeze({ count, list, object, rich, set, text, tree });
