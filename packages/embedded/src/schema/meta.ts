import { convexToJson, jsonToConvex, v } from "convex/values";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Container } from "./shape";
import type { Veil } from "./veil";
import type {
  GenericValidator,
  ObjectFieldType,
  PropertyValidators,
  RecordKeyValidatorJSON,
  ValidatorJSON,
  VOptional,
} from "convex/values";
import type { Both } from "../../../../docs/spec/fields/merge.yaml";
import type { Audience, Bound, Call, Redacted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Sealer } from "../../../../docs/spec/sync/keys.yaml";
import type { Exported, Marked } from "../../../../docs/spec/runtime/schema.yaml";
import type { Scope } from "../../../../docs/spec/mutations/revisions.yaml";

declare const EMBEDDED_MERGE_TYPE: unique symbol;

export interface EmbeddedMergeValidator {
  readonly [EMBEDDED_MERGE_TYPE]: true;
}

export type EmbeddedAnnotatedValidator<Value extends GenericValidator> = Value &
  EmbeddedMergeValidator & {
    asOptional(): EmbeddedAnnotatedValidator<VOptional<Value>>;
  };

export const markValidator = v.object({
  from: v.number(),
  to: v.number(),
  key: v.string(),
  value: v.any(),
});

/** docs/spec/fields/kinds.yaml, Rich */
export const richValidator = () => v.object({ text: v.string(), marks: v.array(markValidator) });

export type EmbeddedMergeMeta =
  | { kind: "text"; of?: string }
  | { kind: "rich" }
  | { kind: "count" }
  | { kind: "set"; member: ValidatorJSON }
  | { kind: "object" | "list" | "tree"; validator: ValidatorJSON; shape: Container };

export interface EmbeddedFieldMeta {
  merge: EmbeddedMergeMeta;
}

/** {@link Marked} */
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

/** {@link Exported} */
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
      // docs/spec/runtime/schema.yaml, Exported
      return {
        type: "record",
        keys: encodeRecordKey(validator.key),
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

/** docs/spec/runtime/bundler.yaml, Finite */
export function ensureFinite(validator: ValidatorJSON, declared: string): void {
  switch (validator.type) {
    case "literal": {
      const value = jsonToConvex(validator.value);
      if (typeof value === "number" && !Number.isFinite(value))
        throw new EmbeddedDefinitionError(
          `${declared}: Infinite or NaN values are not supported in literal validators.`,
        );
      return;
    }
    case "array":
      ensureFinite(validator.value, declared);
      return;
    case "object":
      for (const { fieldType } of Object.values(validator.value)) ensureFinite(fieldType, declared);
      return;
    case "record":
      ensureFinite(validator.values.fieldType, declared);
      return;
    case "union":
      for (const member of validator.value) ensureFinite(member, declared);
      return;
    case "function":
      if (validator.args !== undefined) ensureFinite(validator.args, declared);
      if (validator.returns !== undefined) ensureFinite(validator.returns, declared);
  }
}

function encodeRecordKey(validator: GenericValidator): RecordKeyValidatorJSON {
  if (validator.kind === "id") return { type: "id", tableName: validator.tableName };
  if (validator.kind === "union")
    return { type: "union", value: validator.members.map(encodeRecordKey) };
  if (validator.kind === "string") return { type: "string" };
  throw new EmbeddedDefinitionError(`record key validator cannot be ${validator.kind}`);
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

/** {@link Audience} */
export const sealedMeta = new Annotated<Veil>("convex-embedded:sealed");

/** {@link Audience} {@link Sealer} */
export interface Readers {
  readonly audience: string;
  readonly verified: boolean;
  readonly sealer: boolean;
}

export const readersMeta = new Annotated<Readers>("convex-embedded:readers");

/** {@link Audience} */
export interface Audienced {
  readonly table: string;
}

export const audienceMeta = new Annotated<Audienced>("convex-embedded:audience");

/** {@link Scope} */
export const scopeMeta = new Annotated<Audienced>("convex-embedded:scope");

/** {@link Audience} */
export interface Keyed {
  readonly keyed: string | number | boolean;
}

export const keyedMeta = new Annotated<Keyed>("convex-embedded:keyed");

/** {@link Call} */
export function sealedArguments(fields: PropertyValidators): Record<string, Veil> {
  const sealed: Record<string, Veil> = {};
  for (const [name, field] of Object.entries(fields)) {
    const sealing = sealedMeta.decode(field);
    if (sealing === undefined) continue;
    if (fields[sealing.audience]?.isOptional === "optional")
      throw new EmbeddedDefinitionError(
        `sealed argument ${name} names audience argument ${sealing.audience}, which is optional: an audience argument is required`,
      );
    sealed[name] = sealing;
  }
  return sealed;
}

/** {@link Call} {@link Audience} */
export function sealedAudiences(fields: PropertyValidators, audienced: ReadonlySet<string>): void {
  for (const [name, sealing] of Object.entries(sealedArguments(fields))) {
    const audience = fields[sealing.audience];
    if (sealing.placed !== undefined || audience === undefined) continue;
    if (audience.kind !== "id")
      throw new EmbeddedDefinitionError(
        `sealed argument ${name} names audience argument ${sealing.audience}, which is no v.id`,
      );
    if (!audienced.has(audience.tableName))
      throw new EmbeddedDefinitionError(
        `sealed argument ${name} names audience argument ${sealing.audience}, an id of ${audience.tableName}, which no e.readers membership table names its audience`,
      );
  }
}

/** {@link Call} {@link Bound} */
export function describedSealed(
  fields: PropertyValidators,
): Record<string, Record<string, string>> {
  const described: Record<string, Record<string, string>> = {};
  for (const [name, sealing] of Object.entries(sealedArguments(fields))) {
    const placed = sealing.placed;
    if (placed !== undefined) {
      described[name] = { audience: sealing.audience, ...placed };
      continue;
    }
    if (sealing.file)
      throw new EmbeddedDefinitionError(
        `sealed file argument ${name} seals its bytes to a table field: declare its e.sealed validator in the schema`,
      );
    const audience = fields[sealing.audience];
    described[name] = {
      audience: sealing.audience,
      validator: JSON.stringify(encodeValidator(sealing.validator)),
      ...(audience?.kind === "id" ? { audienceTable: audience.tableName } : {}),
    };
  }
  return described;
}

/** {@link Redacted} */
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

/** {@link Both} */
export function declaredKinds(fields: PropertyValidators): Record<string, string> {
  const declared: Record<string, string> = {};
  for (const [name, field] of Object.entries(fields)) {
    const kind = fieldMeta.decode(field)?.merge.kind;
    if (kind === "text" || kind === "rich") declared[name] = kind;
  }
  return declared;
}
