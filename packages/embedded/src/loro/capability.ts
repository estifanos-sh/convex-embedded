/** Address and materialized projection returned by an authorized replicated query. */
export interface LoroFieldCapability<Projection> {
  readonly field: string;
  readonly projection: Projection;
  readonly rowId: string;
  readonly table: string;
}

/** Construct a capability inside an app-authored query after its authorization checks pass. */
export function loroField<Projection>(
  table: string,
  rowId: string,
  field: string,
  projection: Projection,
): LoroFieldCapability<Projection> {
  if (table.length === 0 || rowId.length === 0 || field.length === 0) {
    throw new Error("Loro field capability address segments must not be empty.");
  }
  return Object.freeze({ field, projection, rowId, table });
}
