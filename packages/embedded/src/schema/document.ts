import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { Value } from "convex/values";

declare const projectionWitness: unique symbol;

export type MergeFieldCapabilityKind = "countField" | "docField" | "setField" | "textField";

export interface MergeFieldCapability<Kind extends MergeFieldCapabilityKind, Value = unknown> {
  readonly field: string;
  readonly kind: Kind;
  readonly rowId: string;
  readonly table: string;
  readonly [projectionWitness]?: Value;
}

/** A declared collaborative document field and its application projection. @typeParam Projection Document value shape. */
export type DocFieldCapability<Projection extends Value = Value> = MergeFieldCapability<
  "docField",
  Projection
>;

/** @internal */
export type DocFieldValidatorValue<Projection extends Value = Value> = Pick<
  DocFieldCapability<Projection>,
  keyof DocFieldCapability<Projection>
>;
/** A declared collaborative text field. */
export type TextFieldCapability = MergeFieldCapability<"textField", string>;
/** A declared collaborative counter field, read and authored as `bigint`. */
export type CountFieldCapability = MergeFieldCapability<"countField", bigint>;
/** A declared collaborative set field. @typeParam Member Set member type. */
export type SetFieldCapability<Member = unknown> = MergeFieldCapability<"setField", Member>;

const CAPABILITY_KINDS: ReadonlySet<string> = new Set<MergeFieldCapabilityKind>([
  "countField",
  "docField",
  "setField",
  "textField",
]);

/** The value as a capability of `kind` (any kind when omitted), or `undefined`. */
export function decodeCapability<Kind extends MergeFieldCapabilityKind = MergeFieldCapabilityKind>(
  value: unknown,
  kind?: Kind,
): MergeFieldCapability<Kind> | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const candidate = value as MergeFieldCapability<Kind>;
  return (kind === undefined ? CAPABILITY_KINDS.has(candidate.kind) : candidate.kind === kind) &&
    typeof candidate.table === "string" &&
    candidate.table.length > 0 &&
    typeof candidate.rowId === "string" &&
    candidate.rowId.length > 0 &&
    typeof candidate.field === "string" &&
    candidate.field.length > 0
    ? candidate
    : undefined;
}

function fieldCapability<Kind extends MergeFieldCapabilityKind, Value>(
  kind: Kind,
  table: string,
  rowId: string,
  field: string,
): MergeFieldCapability<Kind, Value> {
  if (table.length === 0 || rowId.length === 0 || field.length === 0) {
    throw new EmbeddedInvalidArgumentError(
      "Collaborative field capability address segments must not be empty.",
    );
  }
  return Object.freeze({ field, kind, rowId, table }) as MergeFieldCapability<Kind, Value>;
}

/**
 * Declares the address and projection type of a collaborative document field.
 *
 * @typeParam Projection Application-visible document value shape.
 * @param table Replicated table name.
 * @param rowId Row identifier in `table`.
 * @param field Declared document field name.
 * @returns An immutable capability consumed by embedded mutation APIs.
 */
export function docField<Projection extends Value>(
  table: string,
  rowId: string,
  field: string,
): DocFieldCapability<Projection> {
  return fieldCapability("docField", table, rowId, field);
}

/**
 * Declares the address of a collaborative text field.
 *
 * @param table Replicated table name.
 * @param rowId Row identifier in `table`.
 * @param field Declared text field name.
 * @returns An immutable text-field capability.
 */
export function textField(table: string, rowId: string, field: string): TextFieldCapability {
  return fieldCapability("textField", table, rowId, field);
}

/**
 * Declares the address of a collaborative counter field.
 *
 * @param table Replicated table name.
 * @param rowId Row identifier in `table`.
 * @param field Declared counter field name.
 * @returns An immutable counter capability whose values are `bigint`.
 */
export function countField(table: string, rowId: string, field: string): CountFieldCapability {
  return fieldCapability("countField", table, rowId, field);
}

/**
 * Declares the address and member type of a collaborative set field.
 *
 * @typeParam Member Set member type.
 * @param table Replicated table name.
 * @param rowId Row identifier in `table`.
 * @param field Declared set field name.
 * @returns An immutable set-field capability.
 */
export function setField<Member>(
  table: string,
  rowId: string,
  field: string,
): SetFieldCapability<Member> {
  return fieldCapability("setField", table, rowId, field);
}
