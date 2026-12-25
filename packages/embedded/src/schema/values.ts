import { EmbeddedDefinitionError } from "../lib/error";
import { v } from "convex/values";
import type {
  GenericValidator,
  ObjectType,
  PropertyValidators,
  GenericId,
  VArray,
  VFloat64,
  VId,
  VObject,
  VString,
  Value,
} from "convex/values";

import { mapOf, type Shape } from "./shape";
import { audienceMark, decodeValidator } from "./table";
import {
  Annotated,
  audienceMeta,
  fieldMeta,
  keyedMeta,
  readersMeta,
  scopeMeta,
  sealedMeta,
  type EmbeddedAnnotatedValidator,
  type EmbeddedFieldMeta,
  encodeValidator,
} from "./meta";
import type { SealedValidator } from "./sealed";
import { Veil } from "./veil";
import type { Audience, File, Unindexed } from "../../../../docs/spec/fields/sealed.yaml";
import type { Collaborative, Empty, Kinds } from "../../../../docs/spec/runtime/schema.yaml";
import type { Composed } from "../../../../docs/spec/fields/kinds.yaml";
import type { Added, Sealer, Trusted } from "../../../../docs/spec/sync/keys.yaml";
import type { Scope } from "../../../../docs/spec/mutations/revisions.yaml";

export type { Opened, Sealed, SealedValidator } from "./sealed";

/** {@link Collaborative} */
export type EmbeddedValue<Value extends GenericValidator> = EmbeddedAnnotatedValidator<Value>;

// docs/spec/runtime/schema.yaml, Marked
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

/** {@link Kinds} */
export type RichText = {
  text: string;
  marks: { from: number; to: number; key: string; value: Value }[];
};

type RichValidator = VObject<
  RichText,
  { text: VString; marks: VArray<RichText["marks"], typeof markValidator> }
>;

/** {@link Kinds} */
function text(): EmbeddedValue<VString> {
  return annotate(v.string(), { merge: { kind: "text" } });
}

/** {@link Kinds} */
function rich(): EmbeddedValue<RichValidator> {
  return annotate(v.object({ text: v.string(), marks: v.array(markValidator) }), {
    merge: { kind: "rich" },
  });
}

/** {@link Kinds} */
function count(): EmbeddedValue<VFloat64> {
  return annotate(v.number(), { merge: { kind: "count" } });
}

function isObjectValidator(
  fields: PropertyValidators | VObject<Record<string, unknown>, PropertyValidators, "required">,
): fields is VObject<Record<string, unknown>, PropertyValidators, "required"> {
  return decodeValidator(fields) !== undefined;
}

/** {@link Kinds} {@link Empty} */
function object<Fields extends PropertyValidators>(
  fields: Fields,
): EmbeddedValue<VObject<ObjectType<Fields>, Fields>>;
function object<T extends VObject<Record<string, unknown>, PropertyValidators, "required">>(
  fields: T,
): EmbeddedValue<T>;
function object(
  fields: PropertyValidators | VObject<Record<string, unknown>, PropertyValidators, "required">,
): EmbeddedValue<VObject<Record<string, unknown>, PropertyValidators, "required">> {
  const validator = isObjectValidator(fields) ? fields : v.object(fields);
  return annotate(validator, {
    merge: { kind: "object", validator: encodeValidator(validator), shape: mapOf(validator) },
  });
}

/** {@link Kinds} */
function set<T extends GenericValidator & { isOptional: "required" }>(
  member: T,
): EmbeddedValue<VArray<T["type"][], T>> {
  return annotate(v.array(member), {
    merge: { kind: "set", member: encodeValidator(member) },
  });
}

/** {@link Composed} */
function identified(item: GenericValidator): void {
  const kind = fieldMeta.decode(item)?.merge?.kind;
  if (kind !== undefined && kind !== "object")
    throw new EmbeddedDefinitionError(
      `e.${kind} stands as an object's key, never as an item or a node`,
    );
}

/** {@link Kinds} */
function list<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  item: T,
): EmbeddedValue<VArray<(T["type"] & { _id?: string })[], GenericValidator>>;
function list<T extends GenericValidator & { isOptional: "required" }>(
  item: T,
): EmbeddedValue<VArray<T["type"][], T>>;
function list(item: GenericValidator): EmbeddedValue<VArray<unknown[], GenericValidator>> {
  identified(item);
  const plain = item.kind !== "object";
  const validator = plain
    ? v.array(item)
    : v.array(v.object({ ...item.fields, _id: v.optional(v.string()) }));
  const shape: Shape = { kind: "list", item: plain ? { kind: "value" } : mapOf(item) };
  return annotate(validator, {
    merge: { kind: "list", validator: encodeValidator(validator), shape: Object.freeze(shape) },
  });
}

/** {@link Kinds} */
function tree<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  node: T,
): EmbeddedValue<
  VArray<(T["type"] & { _id?: string; parent?: string | number })[], GenericValidator>
> {
  identified(node);
  if (Object.hasOwn(node.fields, "parent"))
    throw new EmbeddedDefinitionError("e.tree's node declares `parent`, which names its parent");
  const validator = v.array(
    v.object({
      ...node.fields,
      _id: v.optional(v.string()),
      parent: v.optional(v.union(v.string(), v.number())),
    }),
  );
  const shape: Shape = Object.freeze({ kind: "tree", item: mapOf(node) });
  return annotate(validator, {
    merge: { kind: "tree", validator: encodeValidator(validator), shape },
  });
}

// docs/spec/runtime/schema.yaml, Marked
function marked<T extends GenericValidator, Meta, Marked extends object>(
  validator: T,
  mark: Annotated<Meta>,
  meta: Meta,
): Marked {
  const base: unknown = Reflect.get(validator, "optional");
  if (typeof base !== "function") throw new EmbeddedDefinitionError("validator has no optional");
  const optional = () => marked(base.call(validator), mark, meta);
  Object.defineProperty(validator, "asOptional", { value: optional });
  Object.defineProperty(validator, "optional", { value: optional });
  return mark.write(validator, Object.freeze(meta));
}

/** {@link Collaborative} */
function annotated(validator: GenericValidator): string | undefined {
  if (fieldMeta.decode(validator) !== undefined) return "a collaborative kind";
  return audienceMark(validator) ?? below(validator);
}

/** {@link Unindexed} */
function opaque(validator: GenericValidator): boolean {
  switch (validator.kind) {
    case "bytes":
    case "any":
      return true;
    case "union":
      return validator.members.some(opaque);
    default:
      return false;
  }
}

/** {@link Unindexed} */
function below(validator: GenericValidator): string | undefined {
  switch (validator.kind) {
    case "object":
      return Object.values(validator.fields)
        .map(annotated)
        .find((found) => found !== undefined);
    case "array":
      return annotated(validator.element);
    case "union":
      return validator.members.map(annotated).find((found) => found !== undefined);
    case "record":
      return annotated(validator.value);
    default:
      return undefined;
  }
}

/** {@link Audience} {@link Unindexed} {@link File} */
function sealed(
  validator: VId<GenericId<"_storage">, "required">,
  audience: string,
): VId<GenericId<"_storage">, "required">;
function sealed<T extends GenericValidator & { isOptional: "required" }>(
  validator: T,
  audience: string,
): SealedValidator<T["type"]>;
function sealed(validator: GenericValidator, audience: string): GenericValidator {
  if (decodeValidator(validator) === undefined)
    throw new EmbeddedDefinitionError("e.sealed takes a Convex validator");
  if (validator.isOptional === "optional")
    throw new EmbeddedDefinitionError("e.sealed takes a required validator; wrap it in v.optional");
  const inside =
    fieldMeta.decode(validator) === undefined ? annotated(validator) : below(validator);
  if (inside !== undefined)
    throw new EmbeddedDefinitionError(
      `e.sealed holds a plain value or one collaborative kind, not ${inside}: an annotated field cannot be sealed`,
    );
  if (audience.length === 0) throw new EmbeddedDefinitionError("e.sealed names no audience field");
  if (opaque(validator))
    throw new EmbeddedDefinitionError(
      "e.sealed holds no bytes: in a keyless audience a plain value of bytes would read as an envelope",
    );
  const sealing = new Veil(validator, audience);
  const merge = fieldMeta.decode(validator);
  const held: GenericValidator = sealing.file ? v.id("_storage") : v.union(v.bytes(), validator);
  return merge === undefined ? marked(held, sealedMeta, sealing) : veiled(held, sealing, merge);
}

/** {@link Unindexed} */
function veiled(
  validator: GenericValidator,
  sealing: Veil,
  merge: EmbeddedFieldMeta,
): GenericValidator {
  const base: unknown = Reflect.get(validator, "optional");
  if (typeof base !== "function") throw new EmbeddedDefinitionError("validator has no optional");
  const optional = () => veiled(base.call(validator), sealing, merge);
  Object.defineProperty(validator, "asOptional", { value: optional });
  Object.defineProperty(validator, "optional", { value: optional });
  sealedMeta.write(validator, sealing);
  return fieldMeta.write(validator, merge);
}

/** {@link Audience} {@link Added} {@link Trusted} */
function readers(audience: string): VString {
  if (audience.length === 0) throw new EmbeddedDefinitionError("e.readers names no audience field");
  return marked(v.string(), readersMeta, { audience, verified: false, sealer: false });
}

/** {@link Audience} */
function audience<TableName extends string>(
  validator: VId<GenericId<TableName>, "required">,
): VId<GenericId<TableName>, "required"> {
  if (decodeValidator(validator)?.kind !== "id")
    throw new EmbeddedDefinitionError("e.audience takes a v.id of the audience table");
  return marked(validator, audienceMeta, { table: validator.tableName });
}

/** {@link Scope} */
function scope<TableName extends string>(
  validator: VId<GenericId<TableName>, "required">,
): VId<GenericId<TableName>, "required"> {
  if (decodeValidator(validator)?.kind !== "id")
    throw new EmbeddedDefinitionError("e.scope takes a v.id of the table its rows belong to");
  return marked(validator, scopeMeta, { table: validator.tableName });
}

/** {@link Audience} */
function keyed<T extends GenericValidator & { isOptional: "required" }>(
  validator: T,
  keyed: T["type"] & (string | number | boolean),
): T {
  if (decodeValidator(validator) === undefined)
    throw new EmbeddedDefinitionError("e.keyed takes a Convex validator");
  if (validator.isOptional === "optional")
    throw new EmbeddedDefinitionError("e.keyed takes a required validator");
  const values: readonly unknown[] | undefined =
    validator.kind === "boolean"
      ? [true, false]
      : validator.kind === "literal"
        ? [validator.value]
        : validator.kind === "union" &&
            validator.members.every((member) => member.kind === "literal")
          ? validator.members.map((member) => (member.kind === "literal" ? member.value : null))
          : undefined;
  if (values === undefined)
    throw new EmbeddedDefinitionError(
      "e.keyed takes a v.boolean(), a v.literal or a union of v.literal",
    );
  if (!values.includes(keyed))
    throw new EmbeddedDefinitionError(
      `e.keyed names ${JSON.stringify(keyed)}, which its validator does not admit`,
    );
  return marked(validator, keyedMeta, { keyed });
}

/** {@link Sealer} */
function sealers(audience: string): VString {
  if (audience.length === 0) throw new EmbeddedDefinitionError("e.sealers names no audience field");
  return marked(v.string(), readersMeta, { audience, verified: true, sealer: true });
}

// docs/engineering/lexicon.yaml, Kinds
/** {@link Collaborative} {@link Kinds} */
export const e = Object.freeze({
  audience,
  count,
  keyed,
  list,
  object,
  readers,
  rich,
  scope,
  sealed,
  sealers,
  set,
  text,
  tree,
});
