import type { JSONValue, ObjectFieldType, ValidatorJSON } from "convex/values";

import { EmbeddedDefinitionError } from "../lib/error";
import { record, text } from "../lib/record";
import type {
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
): Pick<EmbeddedSchemaPlacements, "replicatedTables" | "remoteTables"> {
  const placements = members(value);
  return {
    replicatedTables: strings(placements.replicatedTables),
    remoteTables: strings(placements.remoteTables),
  };
}

/** {@link Analyzed} */
export function decodePlacements(value: unknown): EmbeddedSchemaPlacements {
  const placements = members(value);
  return {
    replicatedTables: strings(placements.replicatedTables),
    remoteTables: strings(placements.remoteTables),
    localTables: strings(placements.localTables),
    merge: named(placements.merge, strings),
    sealed: named(placements.sealed, strings),
    audiences: named(placements.audiences, str),
    keyed: named(placements.keyed, decodeKeyed),
    scopes: named(placements.scopes, str),
    indexes: named(placements.indexes, decodeIndexPlacements),
  };
}

function decodeIndexPlacements(value: unknown): EmbeddedIndexPlacements {
  const indexes = members(value);
  return {
    replicated: strings(indexes.replicated),
    remote: strings(indexes.remote),
    local: strings(indexes.local),
  };
}

/** {@link Analyzed} */
export function decodeMerged(value: unknown): Pick<TableDef, "mergeFields"> {
  const merged: Pick<TableDef, "mergeFields"> = {};
  given(merged, "mergeFields", members(value).mergeFields, (held) => list(held, decodeMergeField));
  return merged;
}

/** {@link Analyzed} */
export function decodeTable(value: unknown): TableDef {
  const table = members(value);
  const { placement } = table;
  const decoded: TableDef = {
    name: str(table.name),
    placement: placement === "replicated" || placement === "device" ? placement : refused(),
    indexes: list(table.indexes, decodeIndex),
    ...decodeMerged(table),
  };
  given(decoded, "sealedFields", table.sealedFields, (held) => list(held, decodeSealedField));
  given(decoded, "readers", table.readers, decodeReaders);
  given(decoded, "keyed", table.keyed, decodeKeyed);
  given(decoded, "audience", table.audience, decodeAudience);
  given(decoded, "scope", table.scope, str);
  given(decoded, "document", table.document, decodeValidator);
  given(decoded, "searchIndexes", table.searchIndexes, (held) => list(held, decodeIndex));
  given(decoded, "vectorIndexes", table.vectorIndexes, (held) => list(held, decodeVectorIndex));
  return decoded;
}

/** {@link Analyzed} */
function decodeVectorIndex(value: unknown): VectorIndexDef {
  const index = members(value);
  const { dimensions } = index;
  return {
    name: str(index.name),
    field: str(index.field),
    dimensions:
      typeof dimensions === "number" &&
      Number.isInteger(dimensions) &&
      dimensions >= 2 &&
      dimensions <= 4096
        ? dimensions
        : refused(),
    filters: strings(index.filters),
    staged: bool(index.staged),
  };
}

function decodeSealedField(value: unknown): SealedFieldDef {
  const sealed = members(value);
  return {
    field: str(sealed.field),
    audience: str(sealed.audience),
    table: str(sealed.table),
    validator: str(sealed.validator),
  };
}

function decodeReaders(value: unknown): ReadersDef {
  const readers = members(value);
  return {
    field: str(readers.field),
    audience: str(readers.audience),
    table: str(readers.table),
    verified: bool(readers.verified),
    sealer: bool(readers.sealer),
  };
}

function decodeKeyed(value: unknown): NonNullable<TableDef["keyed"]> {
  const { field, keyed } = members(value);
  return {
    field: str(field),
    keyed: typeof keyed === "number" || typeof keyed === "boolean" ? keyed : str(keyed),
  };
}

function decodeAudience(value: unknown): NonNullable<TableDef["audience"]> {
  const audience = members(value);
  return { field: str(audience.field), table: str(audience.table) };
}

function decodeIndex(value: unknown): IndexDef {
  const index = members(value);
  return { name: str(index.name), fields: strings(index.fields) };
}

function decodeMergeField(value: unknown): MergeFieldDef {
  const merge = members(value);
  const decoded: MergeFieldDef = { ...decodeMerge(merge), field: str(merge.field) };
  given(decoded, "optional", merge.optional, (held): true => (held === true ? held : refused()));
  return decoded;
}

function decodeMerge(merge: Record<string, unknown>): EmbeddedMergeMeta {
  const { kind } = merge;
  switch (kind) {
    case "text": {
      const meta: Extract<EmbeddedMergeMeta, { kind: "text" }> = { kind };
      given(meta, "of", merge.of, str);
      return meta;
    }
    case "rich":
    case "count":
      return { kind };
    case "set":
      return { kind, member: decodeValidator(merge.member) };
    case "object":
    case "list":
    case "tree":
      return {
        kind,
        validator: decodeValidator(merge.validator),
        shape: decodeShape(merge.shape) ?? refused(),
      };
    default:
      return refused();
  }
}

function decodeValidator(value: unknown): ValidatorJSON {
  const validator = members(value);
  const { type } = validator;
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
    case "literal":
      return { type, value: decodeJson(validator.value) };
    case "id":
      return { type, tableName: str(validator.tableName) };
    case "array":
      return { type, value: decodeValidator(validator.value) };
    case "union":
      return { type, value: list(validator.value, decodeValidator) };
    case "object":
      return { type, value: named(validator.value, decodeField) };
    case "record": {
      const keys = decodeKeys(validator.keys);
      const values = decodeField(validator.values);
      return values.optional
        ? refused()
        : { type, keys, values: { fieldType: values.fieldType, optional: false } };
    }
    case "function": {
      const decoded: Extract<ValidatorJSON, { type: "function" }> = { type };
      given(decoded, "fnType", validator.fnType, (held) =>
        held === "query" || held === "mutation" || held === "action" ? held : refused(),
      );
      given(decoded, "args", validator.args, decodeValidator);
      given(decoded, "returns", validator.returns, decodeValidator);
      return decoded;
    }
    default:
      return refused();
  }
}

function decodeField(value: unknown): ObjectFieldType {
  const field = members(value);
  return { fieldType: decodeValidator(field.fieldType), optional: bool(field.optional) };
}

function decodeKeys(value: unknown): Extract<ValidatorJSON, { type: "record" }>["keys"] {
  const keys = members(value);
  const { type } = keys;
  switch (type) {
    case "string":
      return { type };
    case "id":
      return { type, tableName: str(keys.tableName) };
    case "union":
      return { type, value: list(keys.value, decodeKeys) };
    default:
      return refused();
  }
}

function decodeJson(value: unknown): JSONValue {
  if (value === null || typeof value === "boolean" || typeof value === "number") return value;
  if (Array.isArray(value)) return value.map(decodeJson);
  return typeof value === "string" ? value : named(value, decodeJson);
}

/** {@link Analyzed} */
type Decode<T> = (value: unknown) => T;

/** {@link Analyzed} */
function refused(): never {
  throw new EmbeddedDefinitionError(
    "_embedded/schema.ts holds no schema analysis this package reads: regenerate it.",
  );
}

/** {@link Analyzed} */
function given<T, K extends keyof T>(into: T, key: K, value: unknown, decode: Decode<T[K]>): void {
  if (value !== undefined) into[key] = decode(value);
}

function members(value: unknown): Record<string, unknown> {
  return record(value) ?? refused();
}

function str(value: unknown): string {
  return text(value) ?? refused();
}

function bool(value: unknown): boolean {
  return typeof value === "boolean" ? value : refused();
}

function list<T>(value: unknown, item: Decode<T>): T[] {
  return Array.isArray(value) ? value.map((entry: unknown) => item(entry)) : refused();
}

function strings(value: unknown): string[] {
  return list(value, str);
}

function named<T>(value: unknown, item: Decode<T>): Record<string, T> {
  const decoded: Record<string, T> = {};
  for (const [name, held] of Object.entries(members(value))) decoded[name] = item(held);
  return decoded;
}
