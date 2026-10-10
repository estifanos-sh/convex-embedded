import { EmbeddedInvalidArgumentError } from "../lib/error";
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
import { commitTsPlaceholder } from "../lib/commit";
import { Value, type RowData } from "./value";
import type { StoreBinding } from "../storage/binding";
import { sha256Digest } from "../lib/sha";
import { hex } from "../merge/identity";
import { DocumentSize } from "../lib/size";

const ID_SEP = "|";
const LOCAL_ID_SHAPE = /^[^|]+\|[0-9a-f]{32}$/;

/**
 * Mints this runtime's local document ids: one random prefix, then a counter. The deployment
 * binds a prefix to the identity that first inserts under it, so each partition mints under a
 * prefix of its own.
 */
export class Ids {
  private prefix = randomHex64();
  private counter = 0;

  renew(): void {
    this.prefix = randomHex64();
    this.counter = 0;
  }

  // Minting is the one place a local id string becomes a branded id for its table.
  fresh<T extends string>(table: T): GenericId<T> {
    const counter = this.counter;
    this.counter += 1;
    return `${table}${ID_SEP}${this.prefix}${counter.toString(16).padStart(16, "0")}` as GenericId<T>;
  }
}

const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";

/**
 * The deployment table number a hosted Convex id carries, or `undefined` when the text is no
 * hosted id: base32 text of a varint table number, sixteen bytes and their Fletcher-16 checksum,
 * in its one canonical spelling (convex-backend `crates/value/src/id_v6.rs`,
 * `DeveloperDocumentId::decode`).
 */
export function tableNumber(id: string): number | undefined {
  if (id.length < 31 || id.length > 37) return undefined;
  const bytes: number[] = [];
  let held = 0;
  let bits = 0;
  for (const char of id) {
    const digit = BASE32.indexOf(char);
    if (digit < 0) return undefined;
    held = ((held << 5) | digit) & 0xfff;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      bytes.push((held >> bits) & 0xff);
    }
  }
  if (bits >= 5 || (held & ((1 << bits) - 1)) !== 0) return undefined;
  let table = 0;
  let at = 0;
  for (;;) {
    const byte = bytes[at];
    if (byte === undefined || at >= 5) return undefined;
    table += (byte & 0x7f) * 2 ** (7 * at);
    at += 1;
    if (byte < 0x80) break;
  }
  if (table === 0 || table > 0xffffffff || (at > 1 && bytes[at - 1] === 0)) return undefined;
  if (bytes.length !== at + 18) return undefined;
  let low = 0;
  let high = 0;
  for (const byte of bytes.slice(0, at + 16)) {
    low = (low + byte) & 0xff;
    high = (high + low) & 0xff;
  }
  return bytes[at + 16] === low && bytes[at + 17] === high ? table : undefined;
}

/**
 * The length of the hosted ids the deployment gives `def`'s rows, as the store measures a row it
 * takes (`crates/storage/src/store/views/id.rs` `Hosted::length`): every id of one deployment
 * table has its table number's length, read off any hosted id a mapping of the table names. A
 * table no mapping names yet, and a device table, take the shortest, so a bound measured with it
 * never refuses what the deployment accepts.
 */
export function hostedIdLength(store: Pick<StoreBinding, "id">, def: TableDef): number {
  if (def.placement !== "replicated") return DocumentSize.SHORTEST_ID;
  return store.id.hosted.any(def.name)?.length ?? DocumentSize.SHORTEST_ID;
}

/** The id when it decodes as a hosted Convex id, or `undefined` for anything else. */
export function hosted(id: string): string | undefined {
  return tableNumber(id) === undefined ? undefined : id;
}

/**
 * The stable alias a device gives hosted id `convexId` of the table it holds as `table` while no
 * row it holds maps it, as the store derives it (`crates/storage/src/store/remote.rs`
 * `remote_doc_id_encode`).
 */
export function alias(table: string, convexId: string): string {
  const digest = sha256Digest(
    new TextEncoder().encode(`embedded:projection-local-id\u0000${table}\u0000${convexId}`),
  );
  return `${table}${ID_SEP}${hex(digest.slice(0, 16))}`;
}

/**
 * The device's id for hosted id `convexId` of the table it holds as `table`, read on the calling
 * thread (References): the row or file a mapping binds it to, else its alias; `null` when it
 * carries another table number than the hosted ids the device holds of `table`.
 */
export function localized(
  store: Pick<StoreBinding, "id">,
  table: string,
  convexId: string,
): { id: string; mapped: boolean } | null {
  const mapping = store.id.hosted.peek(table, convexId);
  if (mapping !== undefined) return { id: mapping.localId, mapped: true };
  const held = store.id.hosted.any(table);
  if (held !== undefined && tableNumber(held) !== tableNumber(convexId)) return null;
  return { id: alias(table, convexId), mapped: false };
}

/** The table a local id was minted for, or `undefined` for anything that is not a local id. */
export function owner(id: string): string | undefined {
  return LOCAL_ID_SHAPE.test(id) ? id.slice(0, id.indexOf(ID_SEP)) : undefined;
}

/**
 * The id as `table`'s, or `null` when it is none: a local id minted for `table` or for `held`, the
 * name the store holds the table under. The one place a string earns the table's id brand.
 */
export function known<T extends string>(
  table: T,
  id: string,
  held: string = table,
): GenericId<T> | null {
  const minted = owner(id);
  return minted !== undefined && (minted === table || minted === held)
    ? (id as GenericId<T>)
    : null;
}

function randomHex64(): string {
  const words = globalThis.crypto.getRandomValues(new Uint32Array(2));
  return [...words].map((word) => word.toString(16).padStart(8, "0")).join("");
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
    if (!target)
      throw new EmbeddedInvalidArgumentError(
        `${method}: document must not contain the system field "_id"`,
      );
    if (value._id !== target.id) {
      throw new EmbeddedInvalidArgumentError(
        `${method}: "_id" (${String(value._id)}) does not match the document id ${target.id}`,
      );
    }
  }
  if ("_creationTime" in value) {
    if (!target) {
      throw new EmbeddedInvalidArgumentError(
        `${method}: document must not contain the system field "_creationTime"`,
      );
    }
    if (value._creationTime !== target.creationTime) {
      throw new EmbeddedInvalidArgumentError(
        `${method}: "_creationTime" does not match the stored document`,
      );
    }
  }
}

export function data(value: Record<string, unknown>): RowData {
  const { _id, _creationTime, ...fields } = value;
  return Value.data(fields);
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
      throw new EmbeddedInvalidArgumentError(
        `${what} is not supported: ${JSON.stringify(value) ?? typeof value}`,
      );
  }
}
