declare const projectionWitness: unique symbol;

export interface DocFieldCapability<Projection = unknown> {
  readonly digest: string;
  readonly empty: boolean;
  readonly field: string;
  readonly rowId: string;
  readonly table: string;
  readonly [projectionWitness]?: Projection;
}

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

export function docField<Projection>(
  table: string,
  rowId: string,
  field: string,
  projection: Projection,
): DocFieldCapability<Projection> {
  if (table.length === 0 || rowId.length === 0 || field.length === 0) {
    throw new Error("Collaborative field capability address segments must not be empty.");
  }
  return Object.freeze({
    digest: projectionDigest(projection),
    empty: isEmptyProjection(projection),
    field,
    rowId,
    table,
  });
}

export function isEmptyProjection(projection: unknown): boolean {
  return (
    typeof projection === "object" &&
    projection !== null &&
    !Array.isArray(projection) &&
    Object.keys(projection).length === 0
  );
}

function projectionDigest(projection: unknown): string {
  const json = JSON.stringify(projection ?? null) ?? "null";
  let hash = 0xcbf2_9ce4_8422_2325n;
  for (let index = 0; index < json.length; index += 1) {
    hash = BigInt.asUintN(64, (hash ^ BigInt(json.charCodeAt(index))) * 0x1_0000_01b3n);
  }
  return hash.toString(16);
}
