import type { GenericId } from "convex/values";
import { record } from "../lib/record";
import {
  PENDING_COMMIT_TS,
  type ColEntries,
  type ColValue,
  type StoredDoc,
  type TableDef,
} from "../storage/types";
import { checkObject } from "./codec";
import { commitTsPlaceholder } from "./pending";

export type RawDoc = StoredDoc;

export interface StagedDoc {
  _id: string;
  _creationTime: number;
  data: Record<string, unknown>;
}

const ID_SEP = "|";
let localIdPrefix: string | undefined;
let localIdCounter = 0;

// Minting is the one place a local id string becomes a branded id for its table.
export function createId<T extends string>(table: T): GenericId<T> {
  localIdPrefix ??= randomHex64();
  const counter = localIdCounter;
  localIdCounter += 1;
  return `${table}${ID_SEP}${localIdPrefix}${counter.toString(16).padStart(16, "0")}` as GenericId<T>;
}

const LOCAL_ID_SHAPE = /^[^|]+\|[0-9a-f]{32}$/;

/** The table a local id was minted for, or `undefined` for anything that is not a local id. */
export function tableFromId(id: string): string | undefined {
  return LOCAL_ID_SHAPE.test(id) ? id.slice(0, id.indexOf(ID_SEP)) : undefined;
}

/** The id when `table` knows it, or `null` when it was minted for another table or is no local id. */
export function known<T extends string>(table: T, id: string): GenericId<T> | null {
  return tableFromId(id) === table ? (id as GenericId<T>) : null;
}

function randomHex64(): string {
  const words = new Uint32Array(2);
  globalThis.crypto.getRandomValues(words);
  const [high = 0, low = 0] = words;
  if (high !== 0 || low !== 0) {
    return `${high.toString(16).padStart(8, "0")}${low.toString(16).padStart(8, "0")}`;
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
    cols.push([col.name, column(readFieldPath(data, compileFieldPath(col.field ?? col.name)))]);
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

export function data(value: Record<string, unknown>): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  for (const [key, v] of Object.entries(value)) {
    if (key !== "_id" && key !== "_creationTime") data[key] = v;
  }
  return checkObject(data);
}

/** A value as a column holds it; `what` names the value in the refusal. */
export function column(value: unknown, what = "indexed column value"): ColValue {
  if (value === undefined || value === null) return value;
  if (value === commitTsPlaceholder || value === PENDING_COMMIT_TS) return PENDING_COMMIT_TS;
  switch (typeof value) {
    case "string":
    case "number":
    case "bigint":
    case "boolean":
      return value;
    default:
      throw new Error(`${what} is not supported: ${describeValue(value)}`);
  }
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
  for (const segment of segments) current = record(current)?.[segment];
  return current;
}

function describeValue(value: unknown): string {
  if (typeof value === "number") return Number.isNaN(value) ? "NaN" : String(value);
  if (typeof value === "undefined") return "undefined";
  return JSON.stringify(value) ?? typeof value;
}
