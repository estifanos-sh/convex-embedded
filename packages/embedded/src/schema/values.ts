import { EmbeddedDefinitionError } from "../lib/error";
import { v } from "convex/values";
import type {
  GenericValidator,
  VArray,
  VFloat64,
  VLiteral,
  VObject,
  VString,
  Value,
} from "convex/values";

import type { DocFieldValidatorValue } from "./document";
import {
  fieldMeta,
  type EmbeddedAnnotatedValidator,
  type EmbeddedFieldMeta,
  type EmbeddedMergeValidator,
  validatorJson,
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

type Annotation<Meta extends EmbeddedFieldMeta> = Meta extends { merge: unknown }
  ? EmbeddedMergeValidator
  : unknown;

type PagedFieldValidator<Projection extends Value> = VObject<
  DocFieldValidatorValue<Projection>,
  {
    field: VString;
    kind: VLiteral<"docField">;
    rowId: VString;
    table: VString;
  }
>;

type PagedEmbeddedValue<T extends GenericValidator> = EmbeddedValue<T, "replicated", true> & {
  readonly asOptional: never;
  readonly optional: never;
};

// `optional()` and Convex's undeclared `asOptional` (what `v.optional` calls, and which calls
// `optional()`) both build the optional copy; the wrapper re-stamps it through the original
// `optional` so the annotation survives either spelling.
function annotate<T extends GenericValidator, Meta extends EmbeddedFieldMeta>(
  validator: T,
  meta: Meta,
  allowOptional = true,
): EmbeddedAnnotatedValidator<T, Meta["placement"], Annotation<Meta>> {
  if (fieldMeta.decode(validator) !== undefined) {
    throw new EmbeddedDefinitionError("embedded field annotations cannot be combined");
  }
  const base: unknown = Reflect.get(validator, "optional");
  if (typeof base !== "function") throw new EmbeddedDefinitionError("validator has no optional");
  const optional = allowOptional
    ? () => annotate(base.call(validator), meta)
    : () => {
        throw new EmbeddedDefinitionError("paged document fields cannot be optional");
      };
  Object.defineProperty(validator, "asOptional", { value: optional });
  Object.defineProperty(validator, "optional", { value: optional });
  Object.freeze(meta);
  return fieldMeta.write(validator, meta);
}

/** Creates a replicated collaborative text-field validator. */
function text(): EmbeddedValue<VString, "replicated", true> {
  return annotate(v.string(), { merge: { kind: "text" }, placement: "replicated" });
}

/** Creates a replicated collaborative counter-field validator. */
function count(): EmbeddedValue<VFloat64, "replicated", true> {
  return annotate(v.number(), { merge: { kind: "count" }, placement: "replicated" });
}

/**
 * Creates a replicated collaborative document-field validator.
 *
 * @typeParam T The validator describing the materialized document projection.
 * @param projection The document projection validator.
 */
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
): EmbeddedValue<T, "replicated", true>;
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
  options: { storage: "paged" },
): PagedEmbeddedValue<PagedFieldValidator<T["type"]>>;
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
  options?: { storage: "paged" },
):
  | EmbeddedValue<T, "replicated", true>
  | EmbeddedValue<PagedFieldValidator<T["type"]>, "replicated", true> {
  const meta = {
    merge: {
      kind: "doc" as const,
      projection: validatorJson(projection),
      ...(options?.storage === "paged" ? { paged: true as const } : {}),
    },
    placement: "replicated" as const,
  };
  return options?.storage === "paged"
    ? (annotate(
        v.object({
          field: v.string(),
          kind: v.literal("docField"),
          rowId: v.string(),
          table: v.string(),
        }) as PagedFieldValidator<T["type"]>,
        meta,
        false,
      ) as PagedEmbeddedValue<PagedFieldValidator<T["type"]>>)
    : annotate(projection, meta);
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
  return annotate(v.array(member), {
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
  return annotate(member, { placement: "remote" });
}

/**
 * Marks a field as device-local.
 *
 * @typeParam T The underlying Convex validator.
 * @param member The validator to annotate.
 */
function local<T extends GenericValidator>(member: T): EmbeddedValue<T, "local"> {
  return annotate(member, { placement: "local" });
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
export const e = Object.freeze({ count, doc, local, remote, set, text });
