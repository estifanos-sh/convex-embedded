import { defineTable } from "convex/server";
import type { TableDefinition } from "convex/server";
import { asObjectValidator, v } from "convex/values";
import type { GenericValidator, ObjectType, Validator, VObject } from "convex/values";

import { versionValidator } from "../component/chunked/version";
import { EmbeddedDefinitionError } from "../lib/error";
import { Annotated, audienceMeta, fieldMeta, keyedMeta, readersMeta, sealedMeta } from "./meta";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type {
  Collaborative,
  Defined,
  Local,
  Marked,
  Replicated,
  Versioned,
} from "../../../../docs/spec/runtime/schema.yaml";

/** {@link Defined} */
export type EmbeddedTablePlacement = "replicated" | "local";

/** {@link Marked} */
export interface EmbeddedTableValidator<Placement extends EmbeddedTablePlacement> {
  readonly __embeddedTablePlacement: Placement;
}

export type EmbeddedFields = Record<string, GenericValidator>;
/** {@link Replicated} */
type EmbeddedDocument = Validator<Record<string, unknown>, "required", string>;
type PlacedTable<
  Fields extends EmbeddedFields,
  Placement extends EmbeddedTablePlacement,
> = TableDefinition<VObject<ObjectType<Fields>, Fields> & EmbeddedTableValidator<Placement>>;

/** {@link Replicated} {@link Collaborative} */
export function replicatedTable<DocumentSchema extends EmbeddedDocument>(
  documentSchema: DocumentSchema,
): TableDefinition<DocumentSchema & EmbeddedTableValidator<"replicated">>;
/** {@link Replicated} {@link Collaborative} */
export function replicatedTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "replicated">;
export function replicatedTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"replicated">> {
  return place(defineTable(versioned(documentValidator(documentSchema))), "replicated");
}

/** {@link Versioned} */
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

/** {@link Versioned} */
export const EMBEDDED = "embedded";

/** {@link Local} */
export function localTable<DocumentSchema extends EmbeddedDocument>(
  documentSchema: DocumentSchema,
): TableDefinition<DocumentSchema & EmbeddedTableValidator<"local">>;
/** {@link Local} */
export function localTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "local">;
export function localTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"local">> {
  return place(defineTable(documentValidator(documentSchema)), "local");
}

// docs/spec/runtime/schema.yaml, Marked
function place<V extends GenericValidator, Placement extends EmbeddedTablePlacement>(
  table: TableDefinition<V>,
  placement: Placement,
): TableDefinition<V & EmbeddedTableValidator<Placement>> {
  const helper = placement === "local" ? "localTable" : "replicatedTable";
  const union = table.validator.kind === "union";
  for (const [field, validator] of documentFields(table.validator, helper)) {
    const meta = fieldMeta.decode(validator);
    // docs/spec/runtime/schema.yaml, Collaborative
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
    if (
      named !== undefined &&
      (placement === "local" || (union && (named === "e.readers" || named === "e.keyed")))
    ) {
      throw new EmbeddedDefinitionError(
        `${helper} field ${field} cannot be ${named}: only a top-level field of a replicatedTable is`,
      );
    }
    if (nestedMark(validator, false)) {
      throw new EmbeddedDefinitionError(
        `e.sealed, e.readers and e.keyed must be a top-level field of a replicatedTable: ${field}`,
      );
    }
  }
  return tableMark.write(table, placement);
}

/** {@link Replicated} */
function documentValidator(document: EmbeddedDocument | EmbeddedFields): GenericValidator {
  return asObjectValidator(document);
}

export const tableMark = new Annotated<EmbeddedTablePlacement>("convex-embedded:table");

function isConvexValidator(value: unknown): value is GenericValidator {
  return (
    typeof value === "object" && value !== null && Reflect.get(value, "isConvexValidator") === true
  );
}

/** {@link Marked} */
export function decodeValidator(value: unknown): GenericValidator | undefined {
  return isConvexValidator(value) ? value : undefined;
}

/** {@link Replicated} */
function documentFields(
  validator: GenericValidator,
  helper: string,
): Array<[string, GenericValidator]> {
  if (validator.kind === "object") return Object.entries(validator.fields);
  if (validator.kind === "union")
    return validator.members.flatMap((member) => documentFields(member, helper));
  throw new EmbeddedDefinitionError(`${helper} must declare an object or a union of objects`);
}

/** {@link Audience} */
function audienceMark(validator: GenericValidator): string | undefined {
  if (sealedMeta.decode(validator) !== undefined) return "e.sealed";
  if (readersMeta.decode(validator) !== undefined) return "e.readers";
  if (audienceMeta.decode(validator) !== undefined) return "e.audience";
  if (keyedMeta.decode(validator) !== undefined) return "e.keyed";
  return undefined;
}

/** {@link Audience} */
function nestedMark(validator: GenericValidator, below: boolean): boolean {
  if (
    below &&
    (sealedMeta.decode(validator) !== undefined ||
      readersMeta.decode(validator) !== undefined ||
      audienceMeta.decode(validator) !== undefined ||
      keyedMeta.decode(validator) !== undefined)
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

// docs/spec/runtime/schema.yaml, Collaborative
function hasNestedEmbeddedAnnotation(validator: GenericValidator): boolean {
  const misplaced = (value: GenericValidator, key: boolean, within: boolean): boolean => {
    const merge = fieldMeta.decode(value)?.merge;
    if (merge !== undefined && !key) return true;
    // docs/spec/fields/sealed.yaml, Unindexed
    if (merge !== undefined && sealedMeta.decode(value) !== undefined) return false;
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
