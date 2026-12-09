import { defineTable } from "convex/server";
import type { TableDefinition } from "convex/server";
import { v } from "convex/values";
import type { GenericValidator, ObjectType, Validator, VObject } from "convex/values";

import { versionValidator } from "../component/chunked/version";
import { EmbeddedDefinitionError } from "../lib/error";
import { Annotated, audienceMeta, fieldMeta, readersMeta, sealedMeta } from "./meta";

/** Placement assigned to a table materialized by an embedded client. */
export type EmbeddedTablePlacement = "replicated" | "local";

/** Phantom marker used to preserve a table's embedded placement through type inference. */
export interface EmbeddedTableValidator<Placement extends EmbeddedTablePlacement> {
  readonly __embeddedTablePlacement: Placement;
}

export type EmbeddedFields = Record<string, GenericValidator>;
/** A document validator, as Convex's `defineTable` takes one: an object, or a union of objects. */
type EmbeddedDocument = Validator<Record<string, unknown>, "required", string>;
type PlacedTable<
  Fields extends EmbeddedFields,
  Placement extends EmbeddedTablePlacement,
> = TableDefinition<VObject<ObjectType<Fields>, Fields> & EmbeddedTableValidator<Placement>>;

/**
 * Declares a table replicated between the device and hosted Convex, as Convex's `defineTable`
 * declares one: a device holds the rows a query it holds lists, `replicated.*` functions read and
 * write it on either side, and plain Convex functions read it on the deployment, where its rows
 * hold its plain fields only. Indexes and search indexes work on the device too; a staged or
 * vector index is the deployment's alone. See `/guide/functions`.
 *
 * @typeParam DocumentSchema The table's document validator: an object, or a union of objects, as
 * Convex's `defineTable` takes. A union table declares no collaborative field and no `e.readers`.
 * @param documentSchema The table's document validator.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for a collaborative field or `e.readers`
 * inside a union member, or an `e.*` field below the top level of the row.
 */
export function replicatedTable<DocumentSchema extends EmbeddedDocument>(
  documentSchema: DocumentSchema,
): TableDefinition<DocumentSchema & EmbeddedTableValidator<"replicated">>;
/**
 * Declares a table replicated between the device and hosted Convex, as Convex's `defineTable`
 * declares one. A field declared with an `e.*` builder is collaborative: concurrent writes merge.
 * See `/guide/functions` and `/features/collaborative-fields`.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for an `e.*` field below the top level of
 * the row.
 */
export function replicatedTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "replicated">;
export function replicatedTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"replicated">> {
  return place(defineTable(versioned(documentValidator(documentSchema))), "replicated");
}

/** The row's `embedded` version entries beside its collaborative fields, which the settle's fold
 * writes and no handler reads. */
function versioned(validator: GenericValidator): GenericValidator {
  if (validator.kind !== "object") return validator;
  const fields = Object.entries(validator.fields);
  if (!fields.some(([, field]) => fieldMeta.decode(field) !== undefined)) return validator;
  if (Object.hasOwn(validator.fields, EMBEDDED))
    throw new EmbeddedDefinitionError(
      `replicatedTable field ${EMBEDDED} is reserved beside a collaborative field`,
    );
  return v.object({
    ...validator.fields,
    [EMBEDDED]: v.optional(v.record(v.string(), versionValidator())),
  });
}

/** The row field holding its collaborative fields' version entries. */
export const EMBEDDED = "embedded";

/**
 * Declares a table stored only on the device: `local.*` functions read and write it, it never
 * reaches the deployment, and `reset()` deletes it.
 *
 * @typeParam DocumentSchema The table's document validator: an object, or a union of objects, as
 * Convex's `defineTable` takes.
 * @param documentSchema The table's document validator.
 * @returns A device-local table definition accepted by {@link defineEmbeddedSchema}.
 */
export function localTable<DocumentSchema extends EmbeddedDocument>(
  documentSchema: DocumentSchema,
): TableDefinition<DocumentSchema & EmbeddedTableValidator<"local">>;
/**
 * Declares a table stored only on the device: `local.*` functions read and write it, it never
 * reaches the deployment, and `reset()` deletes it.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A device-local table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for an `e.*` field: a local table holds
 * plain fields only.
 */
export function localTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "local">;
export function localTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"local">> {
  return place(defineTable(documentValidator(documentSchema)), "local");
}

// The placement rides on the table as a hidden property and on its validator type as a phantom
// marker; the stamp is where the runtime mark becomes the type-level one.
function place<V extends GenericValidator, Placement extends EmbeddedTablePlacement>(
  table: TableDefinition<V>,
  placement: Placement,
): TableDefinition<V & EmbeddedTableValidator<Placement>> {
  const helper = placement === "local" ? "localTable" : "replicatedTable";
  const union = table.validator.kind === "union";
  for (const [field, validator] of documentFields(table.validator, helper)) {
    const meta = fieldMeta.decode(validator);
    // A collaborative field's state is keyed by its path in every row of its table; a union
    // member's field is absent from the rows of every other member.
    if (union && meta !== undefined) {
      throw new EmbeddedDefinitionError(
        `${helper} field ${field} is declared inside a union: a union table holds plain fields only`,
      );
    }
    if (placement === "local" && meta !== undefined) {
      throw new EmbeddedDefinitionError(`localTable field ${field} cannot use an e.* annotation`);
    }
    if (hasNestedEmbeddedAnnotation(validator)) {
      throw new EmbeddedDefinitionError(`embedded field annotation must be top-level: ${field}`);
    }
    const named = audienceMark(validator);
    if (named !== undefined && (placement === "local" || (union && named === "e.readers"))) {
      throw new EmbeddedDefinitionError(
        `${helper} field ${field} cannot be ${named}: only a top-level field of a replicatedTable is`,
      );
    }
    if (nestedMark(validator, false)) {
      throw new EmbeddedDefinitionError(
        `e.sealed and e.readers must be a top-level field of a replicatedTable: ${field}`,
      );
    }
  }
  return tableMark.write(table, placement);
}

/** A field map's object validator, as Convex's `defineTable` builds one; a validator as given. */
function documentValidator(document: EmbeddedDocument | EmbeddedFields): GenericValidator {
  return convexValidator(document) ? document : v.object(document);
}

export const tableMark = new Annotated<EmbeddedTablePlacement>("convex-embedded:table");

/** Convex's own test of a validator (convex-js `values/validator.ts` `isValidator`). */
export function convexValidator(value: unknown): value is GenericValidator {
  return (
    typeof value === "object" && value !== null && Reflect.get(value, "isConvexValidator") === true
  );
}

/** Every field a document validator declares, each union member's in turn. */
function documentFields(
  validator: GenericValidator,
  helper: string,
): Array<[string, GenericValidator]> {
  if (validator.kind === "object") return Object.entries(validator.fields);
  if (validator.kind === "union")
    return validator.members.flatMap((member) => documentFields(member, helper));
  throw new EmbeddedDefinitionError(`${helper} must declare an object or a union of objects`);
}

/** The `e.sealed`, `e.readers` or `e.audience` mark a field carries at its top level. */
function audienceMark(validator: GenericValidator): string | undefined {
  if (sealedMeta.decode(validator) !== undefined) return "e.sealed";
  if (readersMeta.decode(validator) !== undefined) return "e.readers";
  if (audienceMeta.decode(validator) !== undefined) return "e.audience";
  return undefined;
}

/** Whether an `e.sealed` or `e.readers` mark sits below the top level of a field. */
function nestedMark(validator: GenericValidator, below: boolean): boolean {
  if (
    below &&
    (sealedMeta.decode(validator) !== undefined ||
      readersMeta.decode(validator) !== undefined ||
      audienceMeta.decode(validator) !== undefined)
  )
    return true;
  switch (validator.kind) {
    case "object":
      return Object.values(validator.fields).some((field) => nestedMark(field, true));
    case "array":
      return nestedMark(validator.element, true);
    case "union":
      return validator.members.some((member) => nestedMark(member, true));
    case "record":
      return nestedMark(validator.value, true);
    default:
      return false;
  }
}

// An `e.object` key, a list item key and a tree node key declare their own kinds, so an `e.*`
// there is a nested kind; anywhere else (a plain object's key, an array element, a union member)
// the schema reads no kind, so an `e.*` there would be silently a plain value.
function hasNestedEmbeddedAnnotation(validator: GenericValidator): boolean {
  const misplaced = (value: GenericValidator, key: boolean, within: boolean): boolean => {
    const merge = fieldMeta.decode(value)?.merge;
    if (merge !== undefined && !key) return true;
    switch (value.kind) {
      case "object": {
        const inside = within || merge?.kind === "object";
        return Object.values(value.fields).some((field) => misplaced(field, inside, inside));
      }
      case "array":
        return merge?.kind === "list" || merge?.kind === "tree"
          ? misplaced(value.element, false, true)
          : misplaced(value.element, false, false);
      case "union":
        return value.members.some((member) => misplaced(member, false, false));
      case "record":
        return misplaced(value.value, false, false);
      default:
        return false;
    }
  };
  return misplaced(validator, true, false);
}
