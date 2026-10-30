import { convexToJson } from "convex/values";
import type {
  GenericValidator,
  ObjectFieldType,
  PropertyValidators,
  RecordKeyValidatorJSON,
  ValidatorJSON,
  VOptional,
} from "convex/values";

declare const EMBEDDED_MERGE_TYPE: unique symbol;

export interface EmbeddedMergeValidator {
  readonly [EMBEDDED_MERGE_TYPE]: true;
}

export type EmbeddedAnnotatedValidator<Value extends GenericValidator> = Value &
  EmbeddedMergeValidator & {
    asOptional(): EmbeddedAnnotatedValidator<VOptional<Value>>;
  };

export type EmbeddedMergeMeta =
  | { kind: "text"; marks?: true }
  | { kind: "count" }
  | { kind: "doc"; projection: ValidatorJSON; shape?: DocumentShape }
  | { kind: "set"; member: ValidatorJSON };

export type EmbeddedMergeKind = EmbeddedMergeMeta["kind"];

/**
 * A document's nested kinds, key by key, as `e.doc` reads them off its projection validator:
 * the same data `Shape` in `./shape` names, spelled here so the metadata stays plain JSON.
 */
export type DocumentShape = {
  readonly kind: "map";
  readonly keys: Readonly<Record<string, unknown>>;
};

export interface EmbeddedFieldMeta {
  merge: EmbeddedMergeMeta;
}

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
    Object.defineProperty(target, this.key, { value });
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
    case "function":
      return {
        type: "function",
        ...(validator.fnType === undefined ? {} : { fnType: validator.fnType }),
        ...(validator.args === undefined ? {} : { args: validatorJson(validator.args) }),
        ...(validator.returns === undefined ? {} : { returns: validatorJson(validator.returns) }),
      };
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
