import { readPointer } from "../lib/pointer";
import type { JSONValue } from "convex/values";
import type { ResultEntry, RuntimeStorageReader } from "../storage/types";
import { isDocFieldCapability } from "../schema/document";
import { hashDocument } from "../lib/hash";
import { pointerPart, validatorIdReferences } from "../schema/id";
import { fromJson } from "./codec";
import { isLocalIdShape, tableFromId } from "./doc";

export interface ResultRow {
  path: string;
  table: string;
  rowId: string;
}

export function decodeSkeleton(bytes: Uint8Array): unknown {
  return fromJson(JSON.parse(new TextDecoder().decode(bytes)) as JSONValue);
}

interface ResultPaths {
  rows: ResultRow[];
  members: ReadonlyMap<string, string>;
}

function decodeResultPaths(bytes: Uint8Array): ResultPaths {
  const parsed = JSON.parse(new TextDecoder().decode(bytes)) as unknown;
  const fields = record(parsed, "retained result paths");
  const rows = array(fields.rows, "retained result paths.rows");
  const shipped = array(fields.members, "retained result paths.members");
  const members = new Map<string, string>();
  for (const entry of shipped) {
    const member = record(entry, "retained result paths.members entry");
    const table = string(member.table, "retained result paths.members entry.table");
    const rowId = string(member.rowId, "retained result paths.members entry.rowId");
    if (members.has(rowId)) {
      throw new Error(`retained result paths has duplicate member ${rowId}`);
    }
    members.set(rowId, table);
  }
  return {
    rows: rows.map((entry) => {
      const row = record(entry, "retained result paths.rows entry");
      return {
        path: string(row.path, "retained result paths.rows entry.path"),
        table: string(row.table, "retained result paths.rows entry.table"),
        rowId: string(row.rowId, "retained result paths.rows entry.rowId"),
      };
    }),
    members,
  };
}

function record(value: unknown, name: string): Record<string, unknown> {
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    return value as Record<string, unknown>;
  }
  throw new Error(`${name} must be an object`);
}

function array(value: unknown, name: string): unknown[] {
  if (Array.isArray(value)) return value;
  throw new Error(`${name} must be an array`);
}

function string(value: unknown, name: string): string {
  if (typeof value === "string") return value;
  throw new Error(`${name} must be a string`);
}

export function decodePaths(bytes: Uint8Array): ResultRow[] {
  return decodeResultPaths(bytes).rows;
}

export interface IdScope {
  tables: readonly string[];
  returns?: unknown;
}

export async function reconstruct(
  entry: ResultEntry,
  store: RuntimeStorageReader,
  scope: IdScope,
): Promise<unknown> {
  const skeleton = decodeSkeleton(entry.skeleton);
  const { rows, members } = decodeResultPaths(entry.paths);
  const localByTable = new Map<string, Map<string, string>>();
  const readTable = async (table: string): Promise<ReadonlyMap<string, string>> => {
    const loaded = localByTable.get(table);
    if (loaded !== undefined) return loaded;
    const reverse = new Map<string, string>();
    for (const mapping of await store.id.page.read(table)) {
      const convexId =
        mapping.mapping === "mapped" || mapping.mapping === "deleted"
          ? mapping.convexId
          : undefined;
      if (convexId !== undefined) reverse.set(convexId, mapping.localId);
    }
    localByTable.set(table, reverse);
    return reverse;
  };
  let root = skeleton;
  for (const row of rows) {
    const localId = (await readTable(row.table)).get(row.rowId);
    if (localId === undefined) {
      throw new Error(
        `retained result references unmapped row ${row.table}/${row.rowId}: storage invariant`,
      );
    }
    const value = await resolveReferencedRow(store, row.table, localId);
    root = splicePointer(root, row.path, value);
  }
  return await localizeIds(root, scope, members, readTable);
}

export class UnattributableIdError extends Error {}

async function localizeIds(
  root: unknown,
  scope: IdScope,
  members: ReadonlyMap<string, string>,
  readTable: (table: string) => Promise<ReadonlyMap<string, string>>,
): Promise<unknown> {
  const positions = collectIdPositions(root);
  for (const reference of validatorIdReferences(scope.returns, root)) {
    if (scope.tables.includes(reference.table)) positions.add(reference.path);
  }
  const hosted: Array<{ path: string; id: string }> = [];
  for (const path of positions) {
    const id = readPointer(root, path);
    if (typeof id === "string" && !isLocalIdShape(id)) hosted.push({ path, id });
  }
  if (hosted.length === 0) return root;
  const pending = new Set(hosted.map((position) => position.id));
  const localById = new Map<string, string>();
  for (const table of scope.tables) {
    if (pending.size === 0) break;
    for (const [convexId, localId] of await readTable(table)) {
      if (pending.delete(convexId)) localById.set(convexId, localId);
    }
  }
  let value = root;
  for (const position of hosted) {
    const localId = localById.get(position.id);
    if (localId === undefined) {
      const table = members.get(position.id);
      if (table === undefined) {
        throw new UnattributableIdError(
          `retained result carries an id no disclosure names, ${position.id} at ${position.path || "/"}`,
        );
      }
      throw new Error(
        `retained result references unmapped id ${table}/${position.id} at ${position.path || "/"}: storage invariant`,
      );
    }
    value = splicePointer(value, position.path, localId);
  }
  return value;
}

function collectIdPositions(root: unknown): Set<string> {
  const positions = new Set<string>();
  const walk = (value: unknown, pointer: string): void => {
    if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return;
    if (Array.isArray(value)) {
      value.forEach((child, index) => walk(child, `${pointer}/${index}`));
      return;
    }
    const record = value as Record<string, unknown>;
    if (isDocFieldCapability(record)) positions.add(`${pointer}/rowId`);
    if (typeof record._id === "string") positions.add(`${pointer}/_id`);
    for (const [key, child] of Object.entries(record)) {
      walk(child, `${pointer}/${pointerPart(key)}`);
    }
  };
  walk(root, "");
  return positions;
}

async function resolveReferencedRow(
  store: RuntimeStorageReader,
  table: string,
  localId: string,
): Promise<unknown> {
  const current = await store.doc.read(table, localId);
  if (current !== undefined) return current;
  const base = await store.doc.base?.read(table, localId);
  if (base !== undefined) return base;
  throw new Error(
    `retained result references absent non-dirty-deleted row ${table}/${localId}: storage invariant`,
  );
}

export function splicePointer(root: unknown, pointer: string, value: unknown): unknown {
  if (pointer === "") return value;
  const parts = pointer
    .split("/")
    .slice(1)
    .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
  let parent = root;
  for (const part of parts.slice(0, -1)) {
    parent = Array.isArray(parent)
      ? parent[Number(part)]
      : (parent as Record<string, unknown>)[part];
  }
  const last = parts.at(-1)!;
  if (Array.isArray(parent)) parent[Number(last)] = value;
  else (parent as Record<string, unknown>)[last] = value;
  return root;
}

export interface ReadAuthority {
  foreign: boolean;
  readonly misses: ReadonlySet<string>;
  readPoint(present: boolean, id?: string): void;
  readRange(indexed: boolean): void;
  readCount(): void;
}

export function createReadAuthority(): ReadAuthority {
  const misses = new Set<string>();
  const authority: ReadAuthority = {
    foreign: false,
    misses,
    readPoint(present, id) {
      if (present) return;
      if (id === undefined) authority.foreign = true;
      else misses.add(id);
    },
    readRange(indexed) {
      if (!indexed) authority.foreign = true;
    },
    readCount() {
      authority.foreign = true;
    },
  };
  return authority;
}

export interface Disclosure {
  members: Set<string>;
  deletedMembers: Set<string>;
  unmapped: number;
  covered: boolean;
}

export interface ReadMemo {
  coveredMemo: string | undefined;
  unresolved?: { key: string; skeletonHash: string; reported: boolean };
}

export function gateDesyncReport(memo: ReadMemo, entry: ResultEntry): boolean {
  const seen = memo.unresolved;
  if (seen !== undefined && seen.key === entry.key && seen.skeletonHash === entry.skeletonHash) {
    if (seen.reported) return false;
    seen.reported = true;
    return true;
  }
  memo.unresolved = { key: entry.key, skeletonHash: entry.skeletonHash, reported: false };
  memo.coveredMemo = undefined;
  return false;
}

export async function readDisclosure(
  entry: ResultEntry,
  store: RuntimeStorageReader,
): Promise<Disclosure> {
  const rows = decodePaths(entry.paths);
  const members = new Set<string>();
  const deletedMembers = new Set<string>();
  let unmapped = 0;
  const localByTable = new Map<string, Map<string, { localId: string; deleted: boolean }>>();
  for (const row of rows) {
    if (!localByTable.has(row.table)) {
      const reverse = new Map<string, { localId: string; deleted: boolean }>();
      for (const mapping of await store.id.page.read(row.table)) {
        const convexId =
          mapping.mapping === "mapped" || mapping.mapping === "deleted"
            ? mapping.convexId
            : undefined;
        if (convexId !== undefined) {
          reverse.set(convexId, {
            localId: mapping.localId,
            deleted: mapping.mapping === "deleted",
          });
        }
      }
      localByTable.set(row.table, reverse);
    }
    const local = localByTable.get(row.table)?.get(row.rowId);
    if (local === undefined) {
      unmapped += 1;
      continue;
    }
    members.add(local.localId);
    if (local.deleted) deletedMembers.add(local.localId);
  }
  return { members, deletedMembers, unmapped, covered: coversSkeleton(entry, rows) };
}

export type CrdtFieldsByTable = ReadonlyMap<string, ReadonlySet<string>>;

export async function outputAgrees(
  disclosure: Disclosure,
  outputIds: ReadonlySet<string>,
  store: RuntimeStorageReader,
  crdtFields: CrdtFieldsByTable,
): Promise<boolean> {
  if (disclosure.unmapped > 0) return false;
  for (const member of disclosure.members) {
    if (
      !outputIds.has(member) &&
      !(await isOptimisticRow(store, tableFromId(member), member, crdtFields))
    ) {
      return false;
    }
  }
  for (const id of outputIds) {
    if (disclosure.members.has(id)) continue;
    if (!(await isOptimisticRow(store, tableFromId(id), id, crdtFields))) return false;
  }
  return true;
}

export async function hasLocalOptimism(
  disclosure: Disclosure,
  outputIds: ReadonlySet<string>,
  store: RuntimeStorageReader,
  crdtFields: CrdtFieldsByTable,
): Promise<boolean> {
  if (disclosure.deletedMembers.size > 0) return true;
  for (const id of outputIds) {
    if (await isOptimisticRow(store, tableFromId(id), id, crdtFields)) return true;
  }
  return false;
}

async function isOptimisticRow(
  store: RuntimeStorageReader,
  table: string,
  id: string,
  crdtFields: CrdtFieldsByTable,
): Promise<boolean> {
  const mapping = await store.id.read(table, id);
  if (mapping === undefined || mapping.mapping === "local") return true;
  const base = await store.doc.base?.read(table, id);
  if (base === undefined) return true;
  const current = await store.doc.read(table, id);
  const omitted = crdtFields.get(table) ?? [];
  return (await hashDocument(current ?? null, omitted)) !== (await hashDocument(base, omitted));
}

function coversSkeleton(entry: ResultEntry, rows: ResultRow[]): boolean {
  const covered = new Set(rows.map((row) => row.path));
  return !uncoveredId(decodeSkeleton(entry.skeleton), "", covered);
}

function uncoveredId(value: unknown, pointer: string, covered: ReadonlySet<string>): boolean {
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return false;
  if (Array.isArray(value)) {
    return value.some((child, index) => uncoveredId(child, `${pointer}/${index}`, covered));
  }
  const record = value as Record<string, unknown>;
  if (typeof record._id === "string") return !covered.has(pointer);
  return Object.entries(record).some(([key, child]) =>
    uncoveredId(child, `${pointer}/${pointerPart(key)}`, covered),
  );
}
