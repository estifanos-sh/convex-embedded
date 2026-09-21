import { record } from "../lib/record";
import { readPointer } from "../lib/pointer";
import { jsonToConvex } from "convex/values";
import { json } from "./codec";
import type { ResultEntry, RuntimeStorageReader } from "../storage/types";
import { capability } from "../schema/document";
import { hashDocument } from "../lib/hash";
import { pointerPart, validatorIdReferences } from "../schema/id";
import { owner } from "./doc";

export interface ResultRow {
  path: string;
  table: string;
  rowId: string;
}

interface ResultPaths {
  rows: ResultRow[];
  members: ReadonlyMap<string, string>;
}

function decodeResultPaths(bytes: Uint8Array): ResultPaths {
  const parsed: unknown = json(new TextDecoder().decode(bytes));
  const paths = fields(parsed, "retained result paths");
  const rows = array(paths.rows, "retained result paths.rows");
  const shipped = array(paths.members, "retained result paths.members");
  const members = new Map<string, string>();
  for (const entry of shipped) {
    const member = fields(entry, "retained result paths.members entry");
    const table = string(member.table, "retained result paths.members entry.table");
    const rowId = string(member.rowId, "retained result paths.members entry.rowId");
    if (members.has(rowId)) {
      throw new Error(`retained result paths has duplicate member ${rowId}`);
    }
    members.set(rowId, table);
  }
  return {
    rows: rows.map((entry) => {
      const row = fields(entry, "retained result paths.rows entry");
      return {
        path: string(row.path, "retained result paths.rows entry.path"),
        table: string(row.table, "retained result paths.rows entry.table"),
        rowId: string(row.rowId, "retained result paths.rows entry.rowId"),
      };
    }),
    members,
  };
}

function fields(value: unknown, name: string): Record<string, unknown> {
  const found = record(value);
  if (found === undefined) throw new Error(`${name} must be an object`);
  return found;
}

function array(value: unknown, name: string): unknown[] {
  if (Array.isArray(value)) return value;
  throw new Error(`${name} must be an array`);
}

function string(value: unknown, name: string): string {
  if (typeof value === "string") return value;
  throw new Error(`${name} must be a string`);
}

export interface IdScope {
  tables: readonly string[];
  returns?: unknown;
}

/** One retained hosted result: its skeleton, the rows it references, and how they map locally. */
export class Retained {
  readonly rows: ResultRow[];
  private readonly members: ReadonlyMap<string, string>;

  constructor(
    readonly entry: ResultEntry,
    private readonly store: RuntimeStorageReader,
  ) {
    const paths = decodeResultPaths(entry.paths);
    this.rows = paths.rows;
    this.members = paths.members;
  }

  static skeleton(bytes: Uint8Array): unknown {
    return jsonToConvex(json(new TextDecoder().decode(bytes)));
  }

  static paths(bytes: Uint8Array): ResultRow[] {
    return decodeResultPaths(bytes).rows;
  }

  /** The hosted result with every referenced row and id translated to its local counterpart. */
  async reconstruct(scope: IdScope): Promise<unknown> {
    const localByTable = new Map<string, Map<string, string>>();
    const readTable = async (table: string): Promise<ReadonlyMap<string, string>> => {
      const loaded = localByTable.get(table);
      if (loaded !== undefined) return loaded;
      const reverse = new Map<string, string>();
      for (const mapping of await this.store.id.page.read(table)) {
        const convexId =
          mapping.mapping === "mapped" || mapping.mapping === "deleted"
            ? mapping.convexId
            : undefined;
        if (convexId !== undefined) reverse.set(convexId, mapping.localId);
      }
      localByTable.set(table, reverse);
      return reverse;
    };
    let root = Retained.skeleton(this.entry.skeleton);
    for (const row of this.rows) {
      const localId = (await readTable(row.table)).get(row.rowId);
      if (localId === undefined) {
        throw new Error(
          `retained result references unmapped row ${row.table}/${row.rowId}: storage invariant`,
        );
      }
      const value = await resolveReferencedRow(this.store, row.table, localId);
      root = splicePointer(root, row.path, value);
    }
    return await localizeIds(root, scope, this.members, readTable);
  }

  /** Which referenced rows the local store maps, and whether the skeleton names any it does not. */
  async disclosure(): Promise<Disclosure> {
    const members = new Set<string>();
    const deletedMembers = new Set<string>();
    let unmapped = 0;
    const localByTable = new Map<string, Map<string, { localId: string; deleted: boolean }>>();
    for (const row of this.rows) {
      if (!localByTable.has(row.table)) {
        const reverse = new Map<string, { localId: string; deleted: boolean }>();
        for (const mapping of await this.store.id.page.read(row.table)) {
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
    const covered = new Set(this.rows.map((row) => row.path));
    return new Disclosure(
      members,
      deletedMembers,
      unmapped,
      !uncoveredId(Retained.skeleton(this.entry.skeleton), "", covered),
    );
  }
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
    if (typeof id === "string" && owner(id) === undefined) hosted.push({ path, id });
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
    const fields = record(value) ?? {};
    if (capability(fields, "docField")) positions.add(`${pointer}/rowId`);
    if (typeof fields._id === "string") positions.add(`${pointer}/_id`);
    for (const [key, child] of Object.entries(fields)) {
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
  const last = parts.pop();
  if (last === undefined) return root;
  let parent = root;
  for (const part of parts) {
    parent = Array.isArray(parent) ? parent[Number(part)] : record(parent)?.[part];
  }
  if (Array.isArray(parent)) parent[Number(last)] = value;
  else {
    const target = record(parent);
    if (target !== undefined) target[last] = value;
  }
  return root;
}

/** Which of one evaluation's reads a hosted result could answer better than the local store. */
export class ReadAuthority {
  foreign = false;
  readonly misses = new Set<string>();

  readPoint(present: boolean, id?: string): void {
    if (present) return;
    if (id === undefined) this.foreign = true;
    else this.misses.add(id);
  }

  readRange(indexed: boolean): void {
    if (!indexed) this.foreign = true;
  }

  readCount(): void {
    this.foreign = true;
  }
}

/** The local standing of a retained result's members. */
export class Disclosure {
  constructor(
    readonly members: ReadonlySet<string>,
    readonly deletedMembers: ReadonlySet<string>,
    readonly unmapped: number,
    readonly covered: boolean,
  ) {}

  /**
   * Whether the retained result still stands against the local evaluation's `outputIds`: a
   * covered result must agree with it row for row, an uncovered one only needs a local
   * optimistic edit to be worth serving.
   */
  stands(
    outputIds: ReadonlySet<string>,
    store: RuntimeStorageReader,
    mergeFields: MergeFieldsByTable,
  ): Promise<boolean> {
    return this.covered
      ? this.agrees(outputIds, store, mergeFields)
      : this.optimistic(outputIds, store, mergeFields);
  }

  private async agrees(
    outputIds: ReadonlySet<string>,
    store: RuntimeStorageReader,
    mergeFields: MergeFieldsByTable,
  ): Promise<boolean> {
    if (this.unmapped > 0) return false;
    for (const member of this.members) {
      if (
        !outputIds.has(member) &&
        !(await optimistic(store, owner(member) ?? "", member, mergeFields))
      ) {
        return false;
      }
    }
    for (const id of outputIds) {
      if (this.members.has(id)) continue;
      if (!(await optimistic(store, owner(id) ?? "", id, mergeFields))) return false;
    }
    return true;
  }

  private async optimistic(
    outputIds: ReadonlySet<string>,
    store: RuntimeStorageReader,
    mergeFields: MergeFieldsByTable,
  ): Promise<boolean> {
    if (this.deletedMembers.size > 0) return true;
    for (const id of outputIds) {
      if (await optimistic(store, owner(id) ?? "", id, mergeFields)) return true;
    }
    return false;
  }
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

export type MergeFieldsByTable = ReadonlyMap<string, ReadonlySet<string>>;

async function optimistic(
  store: RuntimeStorageReader,
  table: string,
  id: string,
  mergeFields: MergeFieldsByTable,
): Promise<boolean> {
  const mapping = await store.id.read(table, id);
  if (mapping === undefined || mapping.mapping === "local") return true;
  const base = await store.doc.base?.read(table, id);
  if (base === undefined) return true;
  const current = await store.doc.read(table, id);
  const omitted = mergeFields.get(table) ?? [];
  return (await hashDocument(current ?? null, omitted)) !== (await hashDocument(base, omitted));
}

function uncoveredId(value: unknown, pointer: string, covered: ReadonlySet<string>): boolean {
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return false;
  if (Array.isArray(value)) {
    return value.some((child, index) => uncoveredId(child, `${pointer}/${index}`, covered));
  }
  const fields = record(value) ?? {};
  if (typeof fields._id === "string") return !covered.has(pointer);
  return Object.entries(fields).some(([key, child]) =>
    uncoveredId(child, `${pointer}/${pointerPart(key)}`, covered),
  );
}
