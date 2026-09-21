import { convexToJson } from "convex/values";
import type {
  GenericValidator,
  ObjectFieldType,
  PropertyValidators,
  RecordKeyValidatorJSON,
  ValidatorJSON,
  VOptional,
} from "convex/values";

declare const EMBEDDED_FIELD_TYPE: unique symbol;
declare const EMBEDDED_MERGE_TYPE: unique symbol;

export interface EmbeddedValidator<Placement extends EmbeddedFieldPlacement> {
  readonly [EMBEDDED_FIELD_TYPE]: Placement;
}

export interface EmbeddedMergeValidator {
  readonly [EMBEDDED_MERGE_TYPE]: true;
}

export type EmbeddedAnnotatedValidator<
  Value extends GenericValidator,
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

/**
 * One hidden mark on a value, keyed by a global symbol so every copy of this module in a process
 * reads the same one. `write` is the one place a runtime mark becomes the phantom type the
 * schema's inference reads, and `decode` the one place it is read back.
 */
export class Annotated<Value> {
  private readonly key: symbol;

  constructor(name: string) {
    this.key = Symbol.for(name);
  }

  write<Marked extends object>(target: object, value: Value): Marked {
    Object.defineProperty(target, this.key, {
      configurable: false,
      enumerable: false,
      value,
      writable: false,
    });
    return target as Marked;
  }

  decode(target: unknown): Value | undefined {
    if (typeof target !== "object" || target === null || !(this.key in target)) return undefined;
    return Reflect.get(target, this.key) as Value;
  }
}

/** The wire form of a `v.*` validator, as Convex's own `exportArgs` would print it. */
export function validatorJson(validator: GenericValidator): ValidatorJSON {
  switch (validator.kind) {
    case "id":
      return { type: "id", tableName: validator.tableName };
    case "float64":
      return { type: "number" };
    case "int64":
      return { type: "bigint" };
    case "literal":
      return { type: "literal", value: convexToJson(validator.value) };
    case "array":
      return { type: "array", value: validatorJson(validator.element) };
    case "object":
      return { type: "object", value: fieldsJson(validator.fields) };
    case "record":
      // Convex's JSON type names string, id, and union keys, but `v.record` also prints the
      // literal keys its validators accept; the checker reads keys as any validator.
      return {
        type: "record",
        keys: validatorJson(validator.key) as RecordKeyValidatorJSON,
        values: { fieldType: validatorJson(validator.value), optional: false },
      };
    case "union":
      return { type: "union", value: validator.members.map(validatorJson) };
    default:
      return { type: validator.kind };
  }
}

export function fieldsJson(fields: PropertyValidators): Record<string, ObjectFieldType> {
  return Object.fromEntries(
    Object.entries(fields).map(([name, field]) => [
      name,
      { fieldType: validatorJson(field), optional: field.isOptional === "optional" },
    ]),
  );
}

export const fieldMeta = new Annotated<EmbeddedFieldMeta>("convex-embedded:field");
