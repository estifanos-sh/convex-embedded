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
import { convexValidator } from "./table";
import {
  Annotated,
  audienceMeta,
  fieldMeta,
  readersMeta,
  sealedMeta,
  type EmbeddedAnnotatedValidator,
  type EmbeddedFieldMeta,
  encodeValidator,
} from "./meta";
import type { SealedValidator } from "./sealed";
import { Sealing } from "./sealing";
import type { Audience, File, Unindexed } from "../../../../docs/spec/fields/sealed.yaml";

export type { Opened, Sealed, SealedValidator } from "./sealed";

/**
 * A Convex validator annotated as a collaborative field and its declared merge kind.
 *
 * @typeParam Value The underlying Convex validator.
 * @remarks Use the {@link e} helpers to create these annotations instead of constructing them.
 */
export type EmbeddedValue<Value extends GenericValidator> = EmbeddedAnnotatedValidator<Value>;

// `optional()` and Convex's undeclared `asOptional` (what `v.optional` calls, and which calls
// `optional()`) both build the optional copy; the wrapper re-stamps it through the original
// `optional` so the annotation survives either spelling.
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

/** A rich text's value: its characters, and each mark over a run of them. */
export type RichText = {
  text: string;
  marks: { from: number; to: number; key: string; value: Value }[];
};

type RichValidator = VObject<
  RichText,
  { text: VString; marks: VArray<RichText["marks"], typeof markValidator> }
>;

/**
 * A collaborative text: a string whose concurrent writes merge as character inserts and
 * removals. A mutation writes the whole string; the engine diffs it against the field as the
 * mutation found it. See `/features/collaborative-fields`.
 */
function text(): EmbeddedValue<VString> {
  return annotate(v.string(), { merge: { kind: "text" } });
}

/**
 * A collaborative rich text: a text read and written as `{ text, marks }`, each mark a `key` and
 * `value` over the characters `from` up to `to`. An insert seeds the characters alone, so its
 * `marks` are `[]` (any mark is `EMBEDDED_INVALID_ARGUMENT`; mark it in a later mutation). See
 * `/features/collaborative-fields`.
 */
function rich(): EmbeddedValue<RichValidator> {
  return annotate(v.object({ text: v.string(), marks: v.array(markValidator) }), {
    merge: { kind: "rich" },
  });
}

/**
 * A collaborative counter: an integer whose concurrent writes merge by adding each write's
 * difference from the value the mutation found.
 */
function count(): EmbeddedValue<VFloat64> {
  return annotate(v.number(), { merge: { kind: "count" } });
}

/**
 * A collaborative object: an object whose concurrent writes merge key by key, where a key
 * declared with an `e.*` kind merges by that kind and every other key is replaced whole. Its value
 * is `{}` until a first write, so its fields must accept an empty object.
 *
 * @param fields The object's field validators, as `v.object` takes them, or a `v.object(...)`.
 */
function object<Fields extends PropertyValidators>(
  fields: Fields,
): EmbeddedValue<VObject<ObjectType<Fields>, Fields>>;
function object<T extends VObject<Record<string, unknown>, PropertyValidators, "required">>(
  fields: T,
): EmbeddedValue<T>;
function object(
  fields: PropertyValidators | VObject<Record<string, unknown>, PropertyValidators, "required">,
): EmbeddedValue<VObject<Record<string, unknown>, PropertyValidators, "required">> {
  const validator = convexValidator(fields) ? fields : v.object(fields);
  return annotate(validator, {
    merge: { kind: "object", validator: encodeValidator(validator), shape: mapOf(validator) },
  });
}

/**
 * A collaborative set: an array, in Convex's value order, whose concurrent writes merge as
 * members added and removed. A member its validator refuses is `EMBEDDED_INVALID_ARGUMENT`.
 *
 * @typeParam T The validator for each set member.
 * @param member The member validator.
 */
function set<T extends GenericValidator & { isOptional: "required" }>(
  member: T,
): EmbeddedValue<VArray<T["type"][], T>> {
  return annotate(v.array(member), {
    merge: { kind: "set", member: encodeValidator(member) },
  });
}

/**
 * A collaborative list: an array of objects, each carrying its engine identity as `_id`, or of
 * plain values (ids of rows, say), each its own identity. An item written without one is new, one
 * missing is removed, and a reorder is a move; an `_id` the field does not hold is
 * `EMBEDDED_INVALID_ARGUMENT`.
 *
 * @param item The item validator.
 */
function list<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  item: T,
): EmbeddedValue<VArray<(T["type"] & { _id?: string })[], GenericValidator>>;
function list<T extends GenericValidator & { isOptional: "required" }>(
  item: T,
): EmbeddedValue<VArray<T["type"][], T>>;
function list(item: GenericValidator): EmbeddedValue<VArray<unknown[], GenericValidator>> {
  const plain = item.kind !== "object";
  const validator = plain
    ? v.array(item)
    : v.array(v.object({ ...item.fields, _id: v.optional(v.string()) }));
  const shape: Shape = { kind: "list", item: plain ? { kind: "value" } : mapOf(item) };
  return annotate(validator, {
    merge: { kind: "list", validator: encodeValidator(validator), shape: Object.freeze(shape) },
  });
}

/**
 * A collaborative tree: one array of nodes in pre-order, each carrying its `_id` and, but a root,
 * the `_id` of its `parent`. A write may name a parent it places new by that node's index in the
 * array. A node that changes parent or place among its siblings is a move.
 *
 * @param node The node validator, an object.
 */
function tree<T extends VObject<Record<string, unknown>, PropertyValidators>>(
  node: T,
): EmbeddedValue<
  VArray<(T["type"] & { _id?: string; parent?: string | number })[], GenericValidator>
> {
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

// `optional()` builds the optional copy through Convex's own; the mark is written again on it so
// `v.optional(e.sealed(...))` keeps it, as `annotate` keeps a kind's.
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

/** The first Embedded annotation anywhere inside `validator`, or `undefined`. */
function annotated(validator: GenericValidator): string | undefined {
  if (fieldMeta.decode(validator) !== undefined) return "a collaborative kind";
  if (sealedMeta.decode(validator) !== undefined) return "e.sealed";
  if (readersMeta.decode(validator) !== undefined) return "e.readers";
  if (audienceMeta.decode(validator) !== undefined) return "e.audience";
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

/**
 * A sealed field: a plain value only the devices of its audience's members read. Every other
 * party, the deployment included, holds an envelope it stores, orders and authorizes on without
 * reading. A replicated handler sees it as `Sealed<T>` on both sides; the application passes `T`
 * at the call and reads `T` from each answer. Reuse the one validator in the table and in the
 * arguments of the mutations that write it.
 *
 * A sealed field holds plain values: a collaborative kind (`e.text`, `e.rich`, and the rest)
 * inside it, and an index or search index over it, are `EMBEDDED_DEFINITION` ({@link Unindexed}).
 * The envelope binds its audience's keyring, its table and its field, never its row: a deployment
 * can move a sealed value between rows of one table and field.
 *
 * `e.sealed(v.id("_storage"), audience)` seals a file ({@link File}): the field holds its id
 * plain, and the bytes it names are sealed on the device at the first call naming the file in
 * such an argument, so the deployment and its storage hold only ciphertext. `ctx.storage.getUrl`
 * of it serves the opened bytes on a member's device.
 *
 * @param validator The plaintext's validator.
 * @param audience The field of the row (and the argument of a mutation writing it) holding the id
 * of the audience row, a row of a table with an {@link e.readers} membership table.
 * @example
 * ```ts
 * const title = e.sealed(v.string(), "team");
 *
 * export default defineEmbeddedSchema({
 *   teams: replicatedTable({ name: v.string() }),
 *   members: replicatedTable({ team: v.id("teams"), user: e.readers("team") }).index(
 *     "by_team_and_user",
 *     ["team", "user"],
 *   ),
 *   notes: replicatedTable({ team: v.id("teams"), title }).index("by_team", ["team"]),
 * });
 * ```
 */
function sealed(
  validator: VId<GenericId<"_storage">, "required">,
  audience: string,
): VId<GenericId<"_storage">, "required">;
function sealed<T extends GenericValidator & { isOptional: "required" }>(
  validator: T,
  audience: string,
): SealedValidator<T["type"]>;
function sealed(validator: GenericValidator, audience: string): GenericValidator {
  if (!convexValidator(validator))
    throw new EmbeddedDefinitionError("e.sealed takes a Convex validator");
  if (validator.isOptional === "optional")
    throw new EmbeddedDefinitionError("e.sealed takes a required validator; wrap it in v.optional");
  const inside = annotated(validator);
  if (inside !== undefined)
    throw new EmbeddedDefinitionError(
      `e.sealed holds plain values only, not ${inside}: a collaborative or annotated field cannot be sealed`,
    );
  if (audience.length === 0) throw new EmbeddedDefinitionError("e.sealed names no audience field");
  const sealing = new Sealing(validator, audience);
  return marked(sealing.file ? v.id("_storage") : v.bytes(), sealedMeta, sealing);
}

/**
 * The principal field of a membership table: each row makes the user it names a member of the
 * audience row its `audience` field names, so the devices of that user's account read that row's
 * sealed fields. A member's device turns its own run's insert of a row into the audience keyring's
 * `Add`, and a deletion into its `Remove`; a row the deployment writes by itself grants no key.
 *
 * Every audience is verified: a member's device adds only a user whose account root it pins
 * under a pin that fits the audience, by its own act or through a member of it; any other user is a
 * pending add, listed in `keys.state.unverified`, which an invite's share admits.
 *
 * @param audience The membership table's field holding the audience row's id.
 */
function readers(audience: string): VString {
  if (audience.length === 0) throw new EmbeddedDefinitionError("e.readers names no audience field");
  return marked(v.string(), readersMeta, { audience, verified: false, sealer: false });
}

/**
 * A table's audience, sealing nothing: the required id of a row of a table an {@link e.readers}
 * membership table names. Its row decides who is admitted to this table's rows on a member's
 * device, which devices link as its room, and the domain its writes rank in ({@link Audience}).
 * An audience whose tables seal no field holds no key.
 *
 * @param validator A required `v.id` of the audience table.
 * @example
 * ```ts
 * export default defineEmbeddedSchema({
 *   teams: replicatedTable({ name: v.string() }),
 *   members: replicatedTable({ team: v.id("teams"), user: e.readers("team") }),
 *   tasks: replicatedTable({ team: e.audience(v.id("teams")), title: v.string() }),
 * });
 * ```
 */
function audience<TableName extends string>(
  validator: VId<GenericId<TableName>, "required">,
): VId<GenericId<TableName>, "required"> {
  if (!convexValidator(validator) || validator.kind !== "id")
    throw new EmbeddedDefinitionError("e.audience takes a v.id of the audience table");
  return marked(validator, audienceMeta, { table: validator.tableName });
}

/**
 * The principal field of a sealers table: each row makes the user it names, a kiosk's own account,
 * a sealer of the audience row its `audience` field names, which seals that row's sealed fields and
 * reads none of them. A member's device turns its own run's insert of a row into the audience
 * keyring's `Add` of the sealer only once its account pinned the sealer's fingerprint, and the
 * sealer seals only while its account pinned the member that added it.
 *
 * @param audience The sealers table's field holding the audience row's id.
 * @example
 * ```ts
 * sealers: replicatedTable({ org: v.id("orgs"), kiosk: e.sealers("org") }).index("by_org", ["org"]),
 * ```
 */
function sealers(audience: string): VString {
  if (audience.length === 0) throw new EmbeddedDefinitionError("e.sealers names no audience field");
  return marked(v.string(), readersMeta, { audience, verified: true, sealer: true });
}

/**
 * Collaborative field validators for `replicatedTable` fields: a field declared with one is
 * read and written as a plain value, and its kind decides how concurrent writes merge.
 *
 * @remarks Each helper records the field's declared merge kind alongside the underlying Convex
 * validator. Each is a top-level field of a replicated table (not of a union table or a
 * `localTable`), or a key of an `e.object`, a list item or a tree node. A write past a field's
 * bounds is refused `EMBEDDED_INADMISSIBLE` (`/features/collaborative-fields`).
 * @example
 * ```ts
 * import { v } from "convex/values";
 *
 * const schema = defineEmbeddedSchema({
 *   documents: replicatedTable({ body: e.text(), title: v.string() }),
 * });
 * ```
 */
export const e = Object.freeze({
  audience,
  count,
  list,
  object,
  readers,
  rich,
  sealed,
  sealers,
  set,
  text,
  tree,
});
