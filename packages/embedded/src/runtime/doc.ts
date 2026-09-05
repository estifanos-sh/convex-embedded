import {
  PENDING_COMMIT_TS,
  type ColEntries,
  type ColValue,
  type StoredDoc,
  type TableDef,
} from "../storage/types";
import { normalizeObject } from "./codec";
import { isPendingCommitTs } from "./pending";

export type RawDoc = StoredDoc;

export interface StagedDoc {
  _id: string;
  _creationTime: number;
  data: Record<string, unknown>;
}

const ID_SEP = "|";
let localIdPrefix: string | undefined;
let localIdCounter = 0;

export function createId(table: string): string {
  localIdPrefix ??= randomHex64();
  const counter = localIdCounter;
  localIdCounter += 1;
  return `${table}${ID_SEP}${localIdPrefix}${counter.toString(16).padStart(16, "0")}`;
}

export function tableFromId(id: string): string {
  const sep = id.indexOf(ID_SEP);
  return sep < 0 ? "" : id.slice(0, sep);
}

const LOCAL_ID_SHAPE = /^[^|]+\|[0-9a-f]{32}$/;

export function isLocalIdShape(id: string): boolean {
  return LOCAL_ID_SHAPE.test(id);
}

export function isLocalIdForTable(table: string, id: string): boolean {
  return isLocalIdShape(id) && tableFromId(id) === table;
}

function randomHex64(): string {
  const crypto = globalThis.crypto as
    | { getRandomValues?: (array: Uint32Array) => Uint32Array }
    | undefined;
  const words = new Uint32Array(2);
  crypto?.getRandomValues?.(words);
  if (words[0] !== 0 || words[1] !== 0) {
    return `${words[0]!.toString(16).padStart(8, "0")}${words[1]!.toString(16).padStart(8, "0")}`;
  }
  return Math.floor(Math.random() * Number.MAX_SAFE_INTEGER)
    .toString(16)
    .padStart(16, "0")
    .slice(0, 16);
}

export function materialize(staged: StagedDoc): RawDoc {
  return {
    ...staged.data,
    _id: staged._id,
    _creationTime: staged._creationTime,
  };
}

export function extractColEntries(def: TableDef, data: Record<string, unknown>): ColEntries {
  const cols: ColEntries = [];
  for (let index = 0; index < def.columns.length; index += 1) {
    const col = def.columns[index]!;
    cols.push([col.name, toColValue(readFieldPath(data, compileFieldPath(col.field ?? col.name)))]);
  }
  return cols;
}

export function assertNoSystemFieldConflict(
  method: string,
  value: Record<string, unknown>,
  target?: { id: string; creationTime: number },
): void {
  if ("_id" in value) {
    if (!target) throw new Error(`${method}: document must not contain the system field "_id"`);
    if (value._id !== target.id) {
      throw new Error(
        `${method}: "_id" (${String(value._id)}) does not match the document id ${target.id}`,
      );
    }
  }
  if ("_creationTime" in value) {
    if (!target) {
      throw new Error(`${method}: document must not contain the system field "_creationTime"`);
    }
    if (value._creationTime !== target.creationTime) {
      throw new Error(`${method}: "_creationTime" does not match the stored document`);
    }
  }
}

export function dataOf(value: Record<string, unknown>): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  for (const [key, v] of Object.entries(value)) {
    if (key !== "_id" && key !== "_creationTime") data[key] = v;
  }
  return normalizeObject(data);
}

function toColValue(value: unknown): ColValue {
  if (value === undefined) return undefined;
  if (value === null) return null;
  if (isPendingCommitTs(value)) return PENDING_COMMIT_TS;
  if (
    typeof value === "string" ||
    typeof value === "bigint" ||
    typeof value === "boolean" ||
    typeof value === "number"
  ) {
    return value;
  }
  throw new Error(`indexed column value is not supported: ${describeValue(value)}`);
}

const fieldPaths = new Map<string, readonly string[]>();

export function compileFieldPath(fieldPath: string): readonly string[] {
  let segments = fieldPaths.get(fieldPath);
  if (!segments) {
    segments = Object.freeze(fieldPath.split("."));
    fieldPaths.set(fieldPath, segments);
  }
  return segments;
}

export function readFieldPath(doc: Record<string, unknown>, segments: readonly string[]): unknown {
  let current: unknown = doc;
  for (const segment of segments) {
    if (typeof current !== "object" || current === null) return undefined;
    current = (current as Record<string, unknown>)[segment];
  }
  return current;
}

function describeValue(value: unknown): string {
  if (typeof value === "number") return Number.isNaN(value) ? "NaN" : String(value);
  if (typeof value === "undefined") return "undefined";
  return JSON.stringify(value) ?? typeof value;
}
