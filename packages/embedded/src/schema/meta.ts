import { convexToJson, v } from "convex/values";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Container } from "./shape";
import type { Sealing } from "./sealing";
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
  | { kind: "text" }
  | { kind: "rich" }
  | { kind: "count" }
  | { kind: "set"; member: ValidatorJSON }
  | { kind: "object" | "list" | "tree"; validator: ValidatorJSON; shape: Container };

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
export function encodeValidator(validator: GenericValidator): ValidatorJSON {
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
      return { type: "array", value: encodeValidator(validator.element) };
    case "object":
      return { type: "object", value: encodeFields(validator.fields) };
    case "record":
      // Convex's JSON type names string, id, and union keys, but `v.record` also prints the
      // literal keys its validators accept; the checker reads keys as any validator.
      return {
        type: "record",
        keys: encodeValidator(validator.key) as RecordKeyValidatorJSON,
        values: { fieldType: encodeValidator(validator.value), optional: false },
      };
    case "union":
      return { type: "union", value: validator.members.map(encodeValidator) };
    case "function":
      return {
        type: "function",
        ...(validator.fnType === undefined ? {} : { fnType: validator.fnType }),
        ...(validator.args === undefined ? {} : { args: encodeValidator(validator.args) }),
        ...(validator.returns === undefined ? {} : { returns: encodeValidator(validator.returns) }),
      };
    default:
      return { type: validator.kind };
  }
}

export function encodeFields(fields: PropertyValidators): Record<string, ObjectFieldType> {
  return Object.fromEntries(
    Object.entries(fields).map(([name, field]) => [
      name,
      { fieldType: encodeValidator(field), optional: field.isOptional === "optional" },
    ]),
  );
}

export const fieldMeta = new Annotated<EmbeddedFieldMeta>("convex-embedded:field");

/** An `e.sealed` field: the validator its plaintext meets and the field naming its audience row. */
export const sealedMeta = new Annotated<Sealing>("convex-embedded:sealed");

/**
 * An `e.readers` field: the field naming the audience row it makes its principal a member of; or,
 * `sealer`, an `e.sealers` field, which makes its principal a sealer of it.
 */
export interface Readers {
  readonly audience: string;
  readonly verified: boolean;
  readonly sealer: boolean;
}

export const readersMeta = new Annotated<Readers>("convex-embedded:readers");

/** An `e.audience` field: the table its id names, whose row is this table's audience. */
export interface Audienced {
  readonly table: string;
}

export const audienceMeta = new Annotated<Audienced>("convex-embedded:audience");

/** Each argument a replicated mutation declares sealed, by name (docs/spec/fields/sealed.yaml, Call). */
export function sealedArguments(fields: PropertyValidators): Record<string, Sealing> {
  const sealed: Record<string, Sealing> = {};
  for (const [name, field] of Object.entries(fields)) {
    const sealing = sealedMeta.decode(field);
    if (sealing === undefined) continue;
    if (fields[sealing.audience] === undefined)
      throw new EmbeddedDefinitionError(
        `sealed argument ${name} names audience ${sealing.audience}, which the function's arguments do not declare`,
      );
    sealed[name] = sealing;
  }
  return sealed;
}

/**
 * What the device's core reads of each sealed argument at the call: its audience argument and the
 * table field its validator sits at, read once every module is evaluated, so a schema that placed
 * it after the function was defined still did.
 */
export function describedSealed(
  sealed: Record<string, Sealing>,
): Record<string, { audience: string; table?: string; field?: string }> {
  const described: Record<string, { audience: string; table?: string; field?: string }> = {};
  for (const [name, sealing] of Object.entries(sealed))
    described[name] = { audience: sealing.audience, ...sealing.placed };
  return described;
}

/** The argument fields Convex registers: each sealed one `v.any()`, as optional as declared, so
 * Convex's own validation never prints a value at it (docs/spec/fields/sealed.yaml, Redacted); a
 * sealed file's id is plain, registered as declared. */
export function redactedFields(fields: PropertyValidators): PropertyValidators {
  const sealed = Object.entries(sealedArguments(fields))
    .filter(([, sealing]) => !sealing.file)
    .map(([name]) => name);
  if (sealed.length === 0) return fields;
  const registered: Record<string, GenericValidator> = { ...fields };
  for (const name of sealed)
    registered[name] = fields[name]?.isOptional === "optional" ? v.optional(v.any()) : v.any();
  return registered;
}

/** Each argument a replicated mutation declares a collaborative whole value, by its merge kind:
 * the arguments a device diffs its held fields against, and the deployment rewrites. */
export function declaredKinds(fields: PropertyValidators): Record<string, string> {
  const declared: Record<string, string> = {};
  for (const [name, field] of Object.entries(fields)) {
    const kind = fieldMeta.decode(field)?.merge.kind;
    if (kind === "text" || kind === "rich") declared[name] = kind;
  }
  return declared;
}
