import { defineTable } from "convex/server";
import type { TableDefinition } from "convex/server";
import { v } from "convex/values";
import type { GenericValidator, ObjectType, Validator, VObject } from "convex/values";
import { Annotated } from "./meta";

/** Placement assigned to a table materialized by an embedded client. */
export type EmbeddedTablePlacement = "replicated" | "local";

/** Phantom marker used to preserve a table's embedded placement through type inference. */
export interface EmbeddedTableValidator<Placement extends EmbeddedTablePlacement> {
  readonly __embeddedTablePlacement: Placement;
}

export type EmbeddedFields = Record<string, GenericValidator>;
/** A document validator, as Convex's `defineTable` takes one: an object, or a union of objects. */
type EmbeddedDocument = Validator<Record<string, unknown>, "required", string>;
export type PlacedTable<
  Fields extends EmbeddedFields,
  Placement extends EmbeddedTablePlacement,
> = TableDefinition<VObject<ObjectType<Fields>, Fields> & EmbeddedTableValidator<Placement>>;

export const tableMark = new Annotated<EmbeddedTablePlacement>("convex-embedded:table");

/**
 * Declares a table replicated between the device and hosted Convex, as Convex's `defineTable`
 * declares one: a device holds the rows a query it holds lists, `replicated.*` functions read and
 * write it on either side, and plain Convex functions read it on the deployment, where its rows
 * hold its plain fields only. Indexes and search indexes work on the device too; a staged or
 * vector index is the deployment's alone. See `/guide/functions`.
 *
 * @typeParam DocumentSchema The table's document validator: an object, or a union of objects, as
 * Convex's `defineTable` takes. A union table declares no collaborative field.
 * @param documentSchema The table's document validator.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION`, from {@link defineEmbeddedSchema}, for a
 * collaborative field (`e.*`) inside a union member or below the top level of the row.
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
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION`, from {@link defineEmbeddedSchema}, for an
 * `e.*` field below the top level of the row, or a document-only kind outside `e.doc`.
 */
export function replicatedTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "replicated">;
export function replicatedTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"replicated">> {
  return tableMark.write(defineTable(documentValidator(documentSchema)), "replicated");
}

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
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION`, from {@link defineEmbeddedSchema}, for an
 * `e.*` field: a local table holds plain fields only.
 */
export function localTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "local">;
export function localTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"local">> {
  return tableMark.write(defineTable(documentValidator(documentSchema)), "local");
}

/** A field map's object validator, as Convex's `defineTable` builds one; a validator as given. */
function documentValidator(document: EmbeddedDocument | EmbeddedFields): GenericValidator {
  return convexValidator(document) ? document : v.object(document);
}

/** Convex's own test of a validator (convex-js `values/validator.ts` `isValidator`). */
export function convexValidator(value: unknown): value is GenericValidator {
  return (
    typeof value === "object" && value !== null && Reflect.get(value, "isConvexValidator") === true
  );
}
