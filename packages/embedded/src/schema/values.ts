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
  validatorJson,
} from "./meta";

/**
 * A Convex validator annotated as a collaborative field and its declared merge kind.
 *
 * @typeParam Value The underlying Convex validator.
 * @remarks Use the {@link e} helpers to create these annotations instead of constructing them.
 */
export type EmbeddedValue<Value extends GenericValidator> = EmbeddedAnnotatedValidator<Value>;

type PagedFieldValidator<Projection extends Value> = VObject<
  DocFieldValidatorValue<Projection>,
  {
    field: VString;
    kind: VLiteral<"docField">;
    rowId: VString;
    table: VString;
  }
>;

type PagedEmbeddedValue<T extends GenericValidator> = EmbeddedValue<T> & {
  readonly asOptional: never;
  readonly optional: never;
};

// `optional()` and Convex's undeclared `asOptional` (what `v.optional` calls, and which calls
// `optional()`) both build the optional copy; the wrapper re-stamps it through the original
// `optional` so the annotation survives either spelling.
function annotate<T extends GenericValidator>(
  validator: T,
  meta: EmbeddedFieldMeta,
  allowOptional = true,
): EmbeddedAnnotatedValidator<T> {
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
function text(): EmbeddedValue<VString> {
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
): EmbeddedValue<T>;
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
  options: { storage: "paged" },
): PagedEmbeddedValue<PagedFieldValidator<T["type"]>>;
function doc<T extends GenericValidator & { isOptional: "required" }>(
  projection: T,
  options?: { storage: "paged" },
): EmbeddedValue<T> | EmbeddedValue<PagedFieldValidator<T["type"]>> {
  const meta = {
    merge: {
      kind: "doc" as const,
      projection: validatorJson(projection),
      ...(options?.storage === "paged" ? { paged: true as const } : {}),
    },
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
): EmbeddedValue<VArray<T["type"][], T>> {
  return annotate(v.array(member), {
    merge: { kind: "set", member: validatorJson(member) },
  });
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
export const e = Object.freeze({ count, doc, set, text });
