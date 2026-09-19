import type { GenericValidator, Validator, ValidatorJSON, VOptional } from "convex/values";

const EMBEDDED_FIELD: unique symbol = Symbol.for("convex-embedded:field");
declare const EMBEDDED_FIELD_TYPE: unique symbol;
declare const EMBEDDED_MERGE_TYPE: unique symbol;

export interface EmbeddedValidator<Placement extends EmbeddedFieldPlacement> {
  readonly [EMBEDDED_FIELD_TYPE]: Placement;
}

export interface EmbeddedMergeValidator {
  readonly [EMBEDDED_MERGE_TYPE]: true;
}

export type EmbeddedAnnotatedValidator<
  Value extends Validator<any, any, any>,
  Placement extends EmbeddedFieldPlacement,
  Annotation = unknown,
> = Value &
  EmbeddedValidator<Placement> & {
    asOptional(): EmbeddedAnnotatedValidator<VOptional<Value>, Placement, Annotation>;
  } & Annotation;

export type EmbeddedFieldPlacement = "replicated" | "remote" | "local";

export type EmbeddedMergeMeta =
  | { kind: "text" }
  | { kind: "count" }
  | { kind: "doc"; projection: ValidatorJSON }
  | { kind: "set"; member: ValidatorJSON };

export type EmbeddedMergeKind = EmbeddedMergeMeta["kind"];

export type EmbeddedFieldMeta =
  | { placement: "replicated"; merge: EmbeddedMergeMeta }
  | { placement: "remote" }
  | { placement: "local" };

type Annotated<Meta extends EmbeddedFieldMeta> = Meta extends { merge: EmbeddedMergeMeta }
  ? EmbeddedMergeValidator
  : unknown;

/**
 * Stamps a validator with its embedded placement (and merge kind) and wraps `asOptional` so the
 * stamp survives it. The stamp lives on the validator under a global symbol so every copy of this
 * module in a process reads the same one; the cast here is where that runtime stamp becomes the
 * phantom type the schema's inference reads.
 */
export function withEmbeddedFieldMeta<T extends GenericValidator, Meta extends EmbeddedFieldMeta>(
  validator: T,
  meta: Meta,
): EmbeddedAnnotatedValidator<T, Meta["placement"], Annotated<Meta>> {
  if (embeddedFieldMeta(validator) !== null) {
    throw new Error("embedded field annotations cannot be combined");
  }
  Object.defineProperty(validator, EMBEDDED_FIELD, {
    configurable: false,
    enumerable: false,
    value: Object.freeze(meta),
    writable: false,
  });
  // Convex keeps `asOptional` off the declared surface, like `json`.
  const optional = (validator as unknown as { asOptional(): GenericValidator }).asOptional.bind(
    validator,
  );
  Object.defineProperty(validator, "asOptional", {
    configurable: false,
    enumerable: false,
    value: () => withEmbeddedFieldMeta(optional(), meta),
    writable: false,
  });
  return validator as EmbeddedAnnotatedValidator<T, Meta["placement"], Annotated<Meta>>;
}

/** The embedded stamp on a validator, or `null` for a plain Convex validator or any other value. */
export function embeddedFieldMeta(value: unknown): EmbeddedFieldMeta | null {
  if (
    typeof value !== "object" ||
    value === null ||
    !("isConvexValidator" in value) ||
    value.isConvexValidator !== true ||
    !(EMBEDDED_FIELD in value)
  ) {
    return null;
  }
  return value[EMBEDDED_FIELD] as EmbeddedFieldMeta;
}

/** A validator's JSON form; Convex keeps the getter internal. */
export function validatorJson(validator: GenericValidator): ValidatorJSON {
  return (validator as unknown as { json: ValidatorJSON }).json;
}
