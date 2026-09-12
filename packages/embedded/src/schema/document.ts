declare const projectionWitness: unique symbol;

export type CrdtFieldCapabilityKind = "countField" | "docField" | "setField" | "textField";

export interface CrdtFieldCapability<Kind extends CrdtFieldCapabilityKind, Value = unknown> {
  readonly field: string;
  readonly kind: Kind;
  readonly rowId: string;
  readonly table: string;
  readonly [projectionWitness]?: Value;
}

/** A declared collaborative document field and its application projection. @typeParam Projection Document value shape. */
export type DocFieldCapability<Projection = unknown> = CrdtFieldCapability<"docField", Projection>;
/** A declared collaborative text field. */
export type TextFieldCapability = CrdtFieldCapability<"textField", string>;
/** A declared collaborative counter field, read and authored as `bigint`. */
export type CountFieldCapability = CrdtFieldCapability<"countField", bigint>;
/** A declared collaborative set field. @typeParam Member Set member type. */
export type SetFieldCapability<Member = unknown> = CrdtFieldCapability<"setField", Member>;

function isFieldCapability<Kind extends CrdtFieldCapabilityKind>(
  value: unknown,
  kind: Kind,
): value is CrdtFieldCapability<Kind> {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as CrdtFieldCapability<Kind>;
  return (
    candidate.kind === kind &&
    typeof candidate.table === "string" &&
    candidate.table.length > 0 &&
    typeof candidate.rowId === "string" &&
    candidate.rowId.length > 0 &&
    typeof candidate.field === "string" &&
    candidate.field.length > 0
  );
}

export function isDocFieldCapability(value: unknown): value is DocFieldCapability<unknown> {
  return isFieldCapability(value, "docField");
}

export function isTextFieldCapability(value: unknown): value is TextFieldCapability {
  return isFieldCapability(value, "textField");
}

export function isCountFieldCapability(value: unknown): value is CountFieldCapability {
  return isFieldCapability(value, "countField");
}

export function isSetFieldCapability(value: unknown): value is SetFieldCapability {
  return isFieldCapability(value, "setField");
}

function fieldCapability<Kind extends CrdtFieldCapabilityKind, Value>(
  kind: Kind,
  table: string,
  rowId: string,
  field: string,
): CrdtFieldCapability<Kind, Value> {
  if (table.length === 0 || rowId.length === 0 || field.length === 0) {
    throw new Error("Collaborative field capability address segments must not be empty.");
  }
  return Object.freeze({ field, kind, rowId, table }) as CrdtFieldCapability<Kind, Value>;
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
export function docField<Projection>(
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
