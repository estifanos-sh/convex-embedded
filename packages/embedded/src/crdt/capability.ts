/** Address and change marker returned by an authorized replicated query. */
declare const projectionWitness: unique symbol;

/**
 * One authorized structural Loro field address.
 *
 * @remarks
 * A capability never carries the document. `digest` is an opaque marker of the field's current
 * materialized projection: `client.loro`'s watch is live exactly while it changes, and comparing it
 * is how an open handle learns that some other writer advanced the durable field. `empty` reports
 * the first-touch case the handle must refuse to overwrite.
 */
export interface DocFieldCapability<Projection = unknown> {
  /** Opaque marker of the field's materialized projection; equal values mean an unchanged field. */
  readonly digest: string;
  /** True only while the field still holds its first-touch empty projection. */
  readonly empty: boolean;
  readonly field: string;
  readonly rowId: string;
  readonly table: string;
  /** Type-only witness for the projection this field materializes. Never present at runtime. */
  readonly [projectionWitness]?: Projection;
}

/**
 * Recognizes a capability by its shape, so the id seam and the handle share one definition of it.
 *
 * @remarks
 * `rowId` is a document id at a key no id walk names — not `_id`, so the skeleton walk misses it,
 * and typed `string` rather than `v.id`, so a `returns` validator misses it too. The capability
 * declares its own table beside it, which is what lets the read seam translate it; this predicate is
 * that declaration, and it lives beside {@link docField} so the seam cannot drift from the mint.
 *
 * @internal
 */
export function isDocFieldCapability(value: unknown): value is DocFieldCapability<unknown> {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as DocFieldCapability<unknown>;
  return (
    typeof candidate.table === "string" &&
    typeof candidate.rowId === "string" &&
    typeof candidate.field === "string" &&
    typeof candidate.digest === "string" &&
    typeof candidate.empty === "boolean"
  );
}

/** Construct a capability inside an app-authored query after its authorization checks pass. */
export function docField<Projection>(
  table: string,
  rowId: string,
  field: string,
  projection: Projection,
): DocFieldCapability<Projection> {
  if (table.length === 0 || rowId.length === 0 || field.length === 0) {
    throw new Error("Loro field capability address segments must not be empty.");
  }
  return Object.freeze({
    digest: projectionDigest(projection),
    empty: isEmptyProjection(projection),
    field,
    rowId,
    table,
  });
}

/** A first-touch structural field materializes to the empty object and nothing else. */
export function isEmptyProjection(projection: unknown): boolean {
  return (
    typeof projection === "object" &&
    projection !== null &&
    !Array.isArray(projection) &&
    Object.keys(projection).length === 0
  );
}

/**
 * FNV-1a over the projection's JSON. This is a change marker, not an integrity check: a collision
 * costs one skipped import that the field's next change repairs, and the causal state itself is
 * never derived from it.
 */
function projectionDigest(projection: unknown): string {
  const json = JSON.stringify(projection ?? null) ?? "null";
  let hash = 0xcbf2_9ce4_8422_2325n;
  for (let index = 0; index < json.length; index += 1) {
    hash = BigInt.asUintN(64, (hash ^ BigInt(json.charCodeAt(index))) * 0x1_0000_01b3n);
  }
  return hash.toString(16);
}
