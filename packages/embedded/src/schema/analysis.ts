import type { JSONValue, ObjectFieldType, ValidatorJSON } from "convex/values";

import { record, text } from "../lib/record";
import type {
  ColumnDef,
  IndexDef,
  MergeFieldDef,
  ReadersDef,
  SealedFieldDef,
  TableDef,
  VectorIndexDef,
} from "../storage/types";
import type {
  EmbeddedIndexPlacements,
  EmbeddedSchemaAnalysis,
  EmbeddedSchemaPlacements,
} from "./define";
import type { EmbeddedMergeMeta } from "./meta";
import { decodeShape } from "./shape";
import type { Analysis } from "../../../../docs/engineering/size.yaml";
import type { Analyzed } from "../../../../docs/spec/runtime/schema.yaml";

/** {@link Analysis} {@link Analyzed} */
export interface SerializedAnalysis {
  readonly placements: string;
  /** {@link Analyzed} */
  readonly tables: Readonly<Record<string, string>>;
}

export function encodeAnalysis(analysis: EmbeddedSchemaAnalysis): SerializedAnalysis {
  return {
    placements: JSON.stringify(analysis.placements),
    tables: Object.fromEntries(
      analysis.storeSchema.tables.map((table) => [table.name, JSON.stringify(table)]),
    ),
  };
}

export function decodeSerializedAnalysis(value: unknown): SerializedAnalysis | undefined {
  const analysis = record(value);
  const placements = text(analysis?.placements);
  const tables = record(analysis?.tables);
  if (placements === undefined || tables === undefined) return undefined;
  const named: Record<string, string> = {};
  for (const [name, table] of Object.entries(tables)) {
    const held = text(table);
    if (held === undefined) return undefined;
    named[name] = held;
  }
  return { placements, tables: named };
}

/** {@link Analyzed} */
export function decodePlaced(
  value: unknown,
): Pick<EmbeddedSchemaPlacements, "replicatedTables" | "remoteTables"> | undefined {
  const placements = record(value);
  const replicatedTables = strings(placements?.replicatedTables);
  const remoteTables = strings(placements?.remoteTables);
  return replicatedTables === undefined || remoteTables === undefined
    ? undefined
    : { replicatedTables, remoteTables };
}

/** {@link Analyzed} */
export function decodePlacements(value: unknown): EmbeddedSchemaPlacements | undefined {
  const placements = record(value);
  const replicatedTables = strings(placements?.replicatedTables);
  const remoteTables = strings(placements?.remoteTables);
  const localTables = strings(placements?.localTables);
  const merge = record(placements?.merge);
  const sealed = record(placements?.sealed);
  const audiences = record(placements?.audiences);
  const keyed = record(placements?.keyed);
  const indexes = record(placements?.indexes);
  if (
    replicatedTables === undefined ||
    remoteTables === undefined ||
    localTables === undefined ||
    merge === undefined ||
    sealed === undefined ||
    audiences === undefined ||
    keyed === undefined ||
    indexes === undefined
  )
    return undefined;
  const placed: EmbeddedSchemaPlacements = {
    replicatedTables,
    remoteTables,
    localTables,
    merge: {},
    sealed: {},
    audiences: {},
    keyed: {},
    scopes: {},
    indexes: {},
  };
  for (const [into, held] of [
    [placed.audiences, audiences],
    [placed.scopes, record(placements?.scopes)],
  ] as const) {
    if (held === undefined) return undefined;
    for (const [table, field] of Object.entries(held)) {
      if (typeof field !== "string") return undefined;
      into[table] = field;
    }
  }
  for (const [table, held] of Object.entries(keyed)) {
    const marked = record(held);
    const field = text(marked?.field);
    const value: unknown = marked?.keyed;
    if (
      field === undefined ||
      (typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean")
    )
      return undefined;
    placed.keyed[table] = { field, keyed: value };
  }
  for (const [into, held] of [
    [placed.merge, merge],
    [placed.sealed, sealed],
  ] as const)
    for (const [table, fields] of Object.entries(held)) {
      const named = strings(fields);
      if (named === undefined) return undefined;
      into[table] = named;
    }
  for (const [table, held] of Object.entries(indexes)) {
    const index = decodeIndexPlacements(held);
    if (index === undefined) return undefined;
    placed.indexes[table] = index;
  }
  return placed;
}

function decodeIndexPlacements(value: unknown): EmbeddedIndexPlacements | undefined {
  const indexes = record(value);
  const replicated = strings(indexes?.replicated);
  const remote = strings(indexes?.remote);
  const local = strings(indexes?.local);
  return replicated === undefined || remote === undefined || local === undefined
    ? undefined
    : { replicated, remote, local };
}

/** {@link Analyzed} */
export function decodeMerged(value: unknown): Pick<TableDef, "mergeFields"> | undefined {
  const table = record(value);
  if (table === undefined) return undefined;
  if (table.mergeFields === undefined) return {};
  const mergeFields = whole(array(table.mergeFields)?.map(decodeMergeField));
  return mergeFields === undefined ? undefined : { mergeFields };
}

/** {@link Analyzed} */
export function decodeTable(value: unknown): TableDef | undefined {
  const table = record(value);
  const name = text(table?.name);
  const placement = table?.placement;
  const columns = whole(array(table?.columns)?.map(decodeColumn));
  const indexes = whole(array(table?.indexes)?.map(decodeIndex));
  if (
    table === undefined ||
    name === undefined ||
    (placement !== "replicated" && placement !== "device") ||
    columns === undefined ||
    indexes === undefined
  )
    return undefined;
  const merged = decodeMerged(table);
  if (merged === undefined) return undefined;
  const decoded: TableDef = { name, placement, columns, indexes, ...merged };
  if (table.sealedFields !== undefined) {
    const sealedFields = whole(array(table.sealedFields)?.map(decodeSealedField));
    if (sealedFields === undefined) return undefined;
    decoded.sealedFields = sealedFields;
  }
  if (table.readers !== undefined) {
    const readers = decodeReaders(table.readers);
    if (readers === undefined) return undefined;
    decoded.readers = readers;
  }
  if (table.keyed !== undefined) {
    const keyed = record(table.keyed);
    const field = text(keyed?.field);
    const value = keyed?.keyed;
    if (
      field === undefined ||
      (typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean")
    )
      return undefined;
    decoded.keyed = { field, keyed: value };
  }
  if (table.audience !== undefined) {
    const audience = record(table.audience);
    const field = text(audience?.field);
    const named = text(audience?.table);
    if (field === undefined || named === undefined) return undefined;
    decoded.audience = { field, table: named };
  }
  if (table.scope !== undefined) {
    if (typeof table.scope !== "string") return undefined;
    decoded.scope = table.scope;
  }
  if (table.document !== undefined) {
    const document = decodeValidator(table.document);
    if (document === undefined) return undefined;
    decoded.document = document;
  }
  const searchIndexes =
    table.searchIndexes === undefined ? [] : whole(array(table.searchIndexes)?.map(decodeIndex));
  const vectorIndexes =
    table.vectorIndexes === undefined
      ? []
      : whole(array(table.vectorIndexes)?.map(decodeVectorIndex));
  if (searchIndexes === undefined || vectorIndexes === undefined) return undefined;
  if (searchIndexes.length > 0) decoded.searchIndexes = searchIndexes;
  if (vectorIndexes.length > 0) decoded.vectorIndexes = vectorIndexes;
  return decoded;
}

/** {@link Analyzed} */
function decodeVectorIndex(value: unknown): VectorIndexDef | undefined {
  const index = record(value);
  const name = text(index?.name);
  const field = text(index?.field);
  const filters = strings(index?.filters);
  const { dimensions, staged } = index ?? {};
  if (name === undefined || field === undefined || filters === undefined) return undefined;
  if (typeof staged !== "boolean" || typeof dimensions !== "number") return undefined;
  return Number.isInteger(dimensions) && dimensions >= 2 && dimensions <= 4096
    ? { name, field, dimensions, filters, staged }
    : undefined;
}

function decodeSealedField(value: unknown): SealedFieldDef | undefined {
  const sealed = record(value);
  const field = text(sealed?.field);
  const audience = text(sealed?.audience);
  const table = text(sealed?.table);
  const validator = text(sealed?.validator);
  return field === undefined ||
    audience === undefined ||
    table === undefined ||
    validator === undefined
    ? undefined
    : { field, audience, table, validator };
}

function decodeReaders(value: unknown): ReadersDef | undefined {
  const readers = record(value);
  const field = text(readers?.field);
  const audience = text(readers?.audience);
  const table = text(readers?.table);
  const verified = readers?.verified;
  const sealer = readers?.sealer;
  return field === undefined ||
    audience === undefined ||
    table === undefined ||
    typeof verified !== "boolean" ||
    typeof sealer !== "boolean"
    ? undefined
    : { field, audience, table, verified, sealer };
}

function decodeColumn(value: unknown): ColumnDef | undefined {
  const column = record(value);
  const name = text(column?.name);
  const field = column?.field;
  if (name === undefined) return undefined;
  if (field === undefined) return { name };
  return typeof field === "string" ? { name, field } : undefined;
}

function decodeIndex(value: unknown): IndexDef | undefined {
  const index = record(value);
  const name = text(index?.name);
  const fields = strings(index?.fields);
  if (name === undefined || fields === undefined) return undefined;
  if (index?.columns === undefined) return { name, fields };
  const columns = strings(index.columns);
  return columns === undefined ? undefined : { name, fields, columns };
}

function decodeMergeField(value: unknown): MergeFieldDef | undefined {
  const merge = record(value);
  const field = text(merge?.field);
  const meta = decodeMerge(merge);
  if (field === undefined || meta === undefined) return undefined;
  if (merge?.optional === undefined) return { ...meta, field };
  return merge.optional === true ? { ...meta, field, optional: true } : undefined;
}

function decodeMerge(merge: Record<string, unknown> | undefined): EmbeddedMergeMeta | undefined {
  switch (merge?.kind) {
    case "text":
      return { kind: "text" };
    case "rich":
      return { kind: "rich" };
    case "count":
      return { kind: "count" };
    case "set": {
      const member = decodeValidator(merge.member);
      return member === undefined ? undefined : { kind: "set", member };
    }
    case "object":
    case "list":
    case "tree": {
      const validator = decodeValidator(merge.validator);
      const shape = decodeShape(merge.shape);
      return validator === undefined || shape === undefined
        ? undefined
        : { kind: merge.kind, validator, shape };
    }
    default:
      return undefined;
  }
}

function decodeValidator(value: unknown): ValidatorJSON | undefined {
  const validator = record(value);
  const type = validator?.type;
  switch (type) {
    case "null":
    case "number":
    case "bigint":
    case "commitTs":
    case "boolean":
    case "string":
    case "bytes":
    case "any":
      return { type };
    case "literal": {
      const literal = decodeJson(validator?.value);
      return literal === undefined ? undefined : { type, value: literal };
    }
    case "id": {
      const tableName = text(validator?.tableName);
      return tableName === undefined ? undefined : { type, tableName };
    }
    case "array": {
      const element = decodeValidator(validator?.value);
      return element === undefined ? undefined : { type, value: element };
    }
    case "union": {
      const members = whole(array(validator?.value)?.map(decodeValidator));
      return members === undefined ? undefined : { type, value: members };
    }
    case "object": {
      const fields = record(validator?.value);
      if (fields === undefined) return undefined;
      const decoded: Record<string, ObjectFieldType> = {};
      for (const [name, field] of Object.entries(fields)) {
        const held = decodeField(field);
        if (held === undefined) return undefined;
        decoded[name] = held;
      }
      return { type, value: decoded };
    }
    case "record": {
      const keys = decodeKeys(validator?.keys);
      const values = decodeField(validator?.values);
      return keys === undefined || values === undefined || values.optional
        ? undefined
        : { type, keys, values: { fieldType: values.fieldType, optional: false } };
    }
    case "function": {
      const fnType = validator?.fnType;
      const args = validator?.args === undefined ? undefined : decodeValidator(validator.args);
      const returns =
        validator?.returns === undefined ? undefined : decodeValidator(validator.returns);
      if (
        (fnType !== undefined &&
          fnType !== "query" &&
          fnType !== "mutation" &&
          fnType !== "action") ||
        (validator?.args !== undefined && args === undefined) ||
        (validator?.returns !== undefined && returns === undefined)
      )
        return undefined;
      return {
        type,
        ...(fnType === undefined ? {} : { fnType }),
        ...(args === undefined ? {} : { args }),
        ...(returns === undefined ? {} : { returns }),
      };
    }
    default:
      return undefined;
  }
}

function decodeField(value: unknown): ObjectFieldType | undefined {
  const field = record(value);
  const fieldType = decodeValidator(field?.fieldType);
  const optional = field?.optional;
  return fieldType === undefined || typeof optional !== "boolean"
    ? undefined
    : { fieldType, optional };
}

function decodeKeys(
  value: unknown,
): Extract<ValidatorJSON, { type: "record" }>["keys"] | undefined {
  const keys = record(value);
  switch (keys?.type) {
    case "string":
      return { type: "string" };
    case "id": {
      const tableName = text(keys.tableName);
      return tableName === undefined ? undefined : { type: "id", tableName };
    }
    case "union": {
      const members = whole(array(keys.value)?.map(decodeKeys));
      return members === undefined ? undefined : { type: "union", value: members };
    }
    default:
      return undefined;
  }
}

function decodeJson(value: unknown): JSONValue | undefined {
  if (value === null || typeof value === "boolean" || typeof value === "number") return value;
  if (typeof value === "string") return value;
  if (Array.isArray(value)) return whole(value.map(decodeJson));
  const fields = record(value);
  if (fields === undefined) return undefined;
  const decoded: Record<string, JSONValue> = {};
  for (const [name, field] of Object.entries(fields)) {
    const held = decodeJson(field);
    if (held === undefined) return undefined;
    decoded[name] = held;
  }
  return decoded;
}

function array(value: unknown): readonly unknown[] | undefined {
  return Array.isArray(value) ? value : undefined;
}

function strings(value: unknown): string[] | undefined {
  return whole(array(value)?.map(text));
}

/** {@link Analyzed} */
function whole<T>(items: readonly (T | undefined)[] | undefined): T[] | undefined {
  if (items === undefined) return undefined;
  const decoded: T[] = [];
  for (const item of items) {
    if (item === undefined) return undefined;
    decoded.push(item);
  }
  return decoded;
}
