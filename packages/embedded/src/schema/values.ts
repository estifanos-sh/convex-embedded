import { v } from "convex/values";
import type { Infer, Validator, ValidatorJSON } from "convex/values";

import {
  type EmbeddedAnnotatedValidator,
  type EmbeddedMergeValidator,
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
  Value extends Validator<any, any, any>,
  Placement extends "replicated" | "remote" | "local",
  Collaborative extends boolean = false,
> = EmbeddedAnnotatedValidator<
  Value,
  Placement,
  Collaborative extends true ? EmbeddedMergeValidator : unknown
>;

/** Creates a replicated collaborative text-field validator. */
function text(): EmbeddedValue<Validator<string>, "replicated", true> {
  return withEmbeddedFieldMeta(v.string(), {
    merge: { kind: "text" },
    placement: "replicated",
  }) as unknown as EmbeddedValue<Validator<string>, "replicated", true>;
}

/** Creates a replicated collaborative counter-field validator. */
function count(): EmbeddedValue<Validator<number>, "replicated", true> {
  return withEmbeddedFieldMeta(v.number(), {
    merge: { kind: "count" },
    placement: "replicated",
  }) as unknown as EmbeddedValue<Validator<number>, "replicated", true>;
}

/**
 * Creates a replicated collaborative document-field validator.
 *
 * @typeParam T The validator describing the materialized document projection.
 * @param projection The document projection validator.
 */
function doc<T extends Validator<any, "required", any>>(
  projection: T,
): EmbeddedValue<T, "replicated", true> {
  const json = (projection as unknown as { json: ValidatorJSON }).json;
  return withEmbeddedFieldMeta(projection, {
    merge: { kind: "doc", projection: json },
    placement: "replicated",
  }) as EmbeddedValue<T, "replicated", true>;
}

/**
 * Creates a replicated collaborative set-field validator.
 *
 * @typeParam T The validator for each set member.
 * @param member The member validator.
 */
function set<T extends Validator<any, "required", any>>(
  member: T,
): EmbeddedValue<Validator<Infer<T>[]>, "replicated", true> {
  const json = (member as unknown as { json: ValidatorJSON }).json;
  return withEmbeddedFieldMeta(v.array(member), {
    merge: { kind: "set", member: json },
    placement: "replicated",
  }) as unknown as EmbeddedValue<Validator<Infer<T>[]>, "replicated", true>;
}

/**
 * Marks a field as hosted-only.
 *
 * @typeParam T The underlying Convex validator.
 * @param member The validator to annotate.
 */
function remote<T extends Validator<any, any, any>>(member: T): EmbeddedValue<T, "remote"> {
  return withEmbeddedFieldMeta(member, { placement: "remote" }) as EmbeddedAnnotatedValidator<
    T,
    "remote"
  >;
}

/**
 * Marks a field as device-local.
 *
 * @typeParam T The underlying Convex validator.
 * @param member The validator to annotate.
 */
function local<T extends Validator<any, any, any>>(member: T): EmbeddedValue<T, "local"> {
  return withEmbeddedFieldMeta(member, { placement: "local" }) as EmbeddedAnnotatedValidator<
    T,
    "local"
  >;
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
