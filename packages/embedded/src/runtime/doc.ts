import type { GenericId } from "convex/values";
import { fieldValue } from "../schema/field";
import {
  PENDING_COMMIT_TS,
  type ColEntries,
  type ColValue,
  type DocWrite,
  type StoredDoc,
  type TableDef,
} from "../storage/types";
import { commitTsPlaceholder, Value } from "./value";

const ID_SEP = "|";
const LOCAL_ID_SHAPE = /^[^|]+\|[0-9a-f]{32}$/;

/** Mints this runtime's local document ids: one random prefix, then a counter. */
export class Ids {
  private readonly prefix = randomHex64();
  private counter = 0;

  // Minting is the one place a local id string becomes a branded id for its table.
  fresh<T extends string>(table: T): GenericId<T> {
    const counter = this.counter;
    this.counter += 1;
    return `${table}${ID_SEP}${this.prefix}${counter.toString(16).padStart(16, "0")}` as GenericId<T>;
  }
}

// Convex encodes a hosted id as base32 text: a table number, sixteen random bytes, a checksum.
const HOSTED_ID_SHAPE = /^[0-9a-z]{28,40}$/;

/** The id when it has the shape of a hosted Convex id, or `undefined` for anything else. */
export function hosted(id: string): string | undefined {
  return HOSTED_ID_SHAPE.test(id) ? id : undefined;
}

/** The table a local id was minted for, or `undefined` for anything that is not a local id. */
export function owner(id: string): string | undefined {
  return LOCAL_ID_SHAPE.test(id) ? id.slice(0, id.indexOf(ID_SEP)) : undefined;
}

/**
 * The id when `table` knows it, or `null` when it was minted for another table or is no local id.
 * The one place a string earns the table's id brand: the table name is minted into the id.
 */
export function known<T extends string>(table: T, id: string): GenericId<T> | null {
  return owner(id) === table ? (id as GenericId<T>) : null;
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

/** The document a staged write reads back as. */
export function materialize(write: DocWrite): StoredDoc {
  return { ...write.data, _id: write.id, _creationTime: write.creationTime };
}

export function extractColEntries(def: TableDef, data: Record<string, unknown>): ColEntries {
  return def.columns.map((col) => [col.name, column(fieldValue(data, col.field ?? col.name))]);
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
  const { _id, _creationTime, ...fields } = value;
  return Value.object(fields);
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
      throw new Error(`${what} is not supported: ${JSON.stringify(value) ?? typeof value}`);
  }
}
