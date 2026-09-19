import { v } from "convex/values";
import type { GenericValidator, VArray, VFloat64, VString } from "convex/values";

import {
  type EmbeddedAnnotatedValidator,
  type EmbeddedMergeValidator,
  validatorJson,
  withEmbeddedFieldMeta,
} from "./meta";

/**
 * A Convex validator annotated with its embedded replication and merge behavior.
 *
 * @typeParam Value The underlying Convex validator.
 * @typeParam Placement Where this field is materialized.
 * @typeParam Collaborative Whether the field is a collaborative merge root.
 * @remarks Use the {@link e} helpers to create these annotations instead of constructing them.
 */
export type EmbeddedValue<
  Value extends GenericValidator,
  Placement extends "replicated" | "remote" | "local",
  Collaborative extends boolean = false,
> = EmbeddedAnnotatedValidator<
  Value,
  Placement,
  Collaborative extends true ? EmbeddedMergeValidator : unknown
>;

/** Creates a replicated collaborative text-field validator. */
function text(): EmbeddedValue<VString, "replicated", true> {
  return withEmbeddedFieldMeta(v.string(), { merge: { kind: "text" }, placement: "replicated" });
}

/** Creates a replicated collaborative counter-field validator. */
function count(): EmbeddedValue<VFloat64, "replicated", true> {
  return withEmbeddedFieldMeta(v.number(), { merge: { kind: "count" }, placement: "replicated" });
}

/**
 * Creates a replicated collaborative document-field validator.
 *
 * @typeParam T The validator describing the materialized document projection.
 * @param projection The document projection validator.
 */
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
): EmbeddedValue<T, "replicated", true> {
  return withEmbeddedFieldMeta(projection, {
    merge: { kind: "doc", projection: validatorJson(projection) },
    placement: "replicated",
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
): EmbeddedValue<VArray<T["type"][], T>, "replicated", true> {
  return withEmbeddedFieldMeta(v.array(member), {
    merge: { kind: "set", member: validatorJson(member) },
    placement: "replicated",
  });
}

/**
 * Marks a field as hosted-only.
 *
 * @typeParam T The underlying Convex validator.
 * @param member The validator to annotate.
 */
function remote<T extends GenericValidator>(member: T): EmbeddedValue<T, "remote"> {
  return withEmbeddedFieldMeta(member, { placement: "remote" });
}

/**
 * Marks a field as device-local.
 *
 * @typeParam T The underlying Convex validator.
 * @param member The validator to annotate.
 */
function local<T extends GenericValidator>(member: T): EmbeddedValue<T, "local"> {
  return withEmbeddedFieldMeta(member, { placement: "local" });
}

/**
 * Embedded field validators for schema definitions.
 *
 * @remarks Each helper records placement and, for collaborative fields, the declared merge kind
 * alongside the underlying Convex validator.
 * @example
 * ```ts
 * import { v } from "convex/values";
 *
 * const schema = defineEmbeddedSchema({
 *   documents: replicatedTable({ body: e.text(), metadata: e.local(v.string()) }),
 * });
 * ```
 */
export const e: Readonly<{
  count: typeof count;
  local: typeof local;
  doc: typeof doc;
  remote: typeof remote;
  set: typeof set;
  text: typeof text;
}> = Object.freeze({ count, doc, local, remote, set, text });
