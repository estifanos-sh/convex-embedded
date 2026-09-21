import { record, text } from "../lib/record";
import { Pointer } from "../lib/pointer";
import { jsonToConvex } from "convex/values";
import type { ResultEntry, RuntimeStorageReader } from "../storage/types";
import { capability } from "../schema/document";
import { hashDocument } from "../lib/hash";
import { pointerPart, validatorIdReferences } from "../schema/id";
import { Value } from "./value";
import { owner } from "./doc";

export interface ResultRow {
  path: string;
  table: string;
  rowId: string;
}

export interface IdScope {
  tables: readonly string[];
  returns?: unknown;
}

/** The local standing of a retained result's members. */
export interface Disclosure {
  members: ReadonlySet<string>;
  deletedMembers: ReadonlySet<string>;
  unmapped: number;
  covered: boolean;
}

export interface ReadMemo {
  coveredMemo: string | undefined;
  unresolved?: { key: string; skeletonHash: string; reported: boolean };
}

export type MergeFieldsByTable = ReadonlyMap<string, ReadonlySet<string>>;

type LocalIds = ReadonlyMap<string, { localId: string; deleted: boolean }>;

export class UnattributableIdError extends Error {}

function fields(value: unknown, name: string): Record<string, unknown> {
  const found = record(value);
  if (found === undefined) throw new Error(`${name} must be an object`);
  return found;
}

function string(value: unknown, name: string): string {
  const found = text(value);
  if (found === undefined) throw new Error(`${name} must be a string`);
  return found;
}

/** One retained hosted result: its skeleton, the rows it references, and how they map locally. */
export class Retained {
  readonly rows: ResultRow[];
  private readonly members = new Map<string, string>();
  private readonly locals = new Map<string, Promise<LocalIds>>();

  constructor(
    readonly entry: ResultEntry,
    private readonly store: RuntimeStorageReader,
  ) {
    const paths = fields(
      Value.parse(new TextDecoder().decode(entry.paths)),
      "retained result paths",
    );
    if (!Array.isArray(paths.rows)) throw new Error("retained result paths.rows must be an array");
    if (!Array.isArray(paths.members)) {
      throw new Error("retained result paths.members must be an array");
    }
    for (const entry of paths.members) {
      const member = fields(entry, "retained result paths.members entry");
      const table = string(member.table, "retained result paths.members entry.table");
      const rowId = string(member.rowId, "retained result paths.members entry.rowId");
      if (this.members.has(rowId)) {
        throw new Error(`retained result paths has duplicate member ${rowId}`);
      }
      this.members.set(rowId, table);
    }
    this.rows = paths.rows.map((entry) => {
      const row = fields(entry, "retained result paths.rows entry");
      return {
        path: string(row.path, "retained result paths.rows entry.path"),
        table: string(row.table, "retained result paths.rows entry.table"),
        rowId: string(row.rowId, "retained result paths.rows entry.rowId"),
      };
    });
  }

  static skeleton(bytes: Uint8Array): unknown {
    return jsonToConvex(Value.parse(new TextDecoder().decode(bytes)));
  }

  /** The hosted result with every referenced row and id translated to its local counterpart. */
  async reconstruct(scope: IdScope): Promise<unknown> {
    let root = Retained.skeleton(this.entry.skeleton);
    for (const row of this.rows) {
      const localId = (await this.local(row.table)).get(row.rowId)?.localId;
      if (localId === undefined) {
        throw new Error(
          `retained result references unmapped row ${row.table}/${row.rowId}: storage invariant`,
        );
      }
      const current =
        (await this.store.doc.read(row.table, localId)) ??
        (await this.store.doc.base?.read(row.table, localId));
      if (current === undefined) {
        throw new Error(
          `retained result references absent non-dirty-deleted row ${row.table}/${localId}: storage invariant`,
        );
      }
      root = Pointer.write(root, row.path, current);
    }
    return await this.localizeIds(root, scope);
  }

  /** Which referenced rows the local store maps, and whether the skeleton names any it does not. */
  async disclosure(): Promise<Disclosure> {
    const members = new Set<string>();
    const deletedMembers = new Set<string>();
    let unmapped = 0;
    for (const row of this.rows) {
      const local = (await this.local(row.table)).get(row.rowId);
      if (local === undefined) {
        unmapped += 1;
        continue;
      }
      members.add(local.localId);
      if (local.deleted) deletedMembers.add(local.localId);
    }
    const covered = new Set(this.rows.map((row) => row.path));
    return {
      members,
      deletedMembers,
      unmapped,
      covered: !uncoveredId(Retained.skeleton(this.entry.skeleton), "", covered),
    };
  }

  /**
   * Whether the retained result still stands against the local evaluation's `outputIds`: a
   * covered result must agree with it row for row, an uncovered one only needs a local
   * optimistic edit to be worth serving.
   */
  async stands(
    disclosure: Disclosure,
    outputIds: ReadonlySet<string>,
    mergeFields: MergeFieldsByTable,
  ): Promise<boolean> {
    if (!disclosure.covered) {
      if (disclosure.deletedMembers.size > 0) return true;
      for (const id of outputIds) {
        if (await this.optimistic(id, mergeFields)) return true;
      }
      return false;
    }
    if (disclosure.unmapped > 0) return false;
    for (const member of disclosure.members) {
      if (!outputIds.has(member) && !(await this.optimistic(member, mergeFields))) return false;
    }
    for (const id of outputIds) {
      if (!disclosure.members.has(id) && !(await this.optimistic(id, mergeFields))) return false;
    }
    return true;
  }

  /** Whether a reconstruction failure against this entry is the first the memo has seen. */
  reportable(memo: ReadMemo): boolean {
    const { entry } = this;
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

  private async localizeIds(root: unknown, scope: IdScope): Promise<unknown> {
    const positions = idPositions(root);
    for (const reference of validatorIdReferences(scope.returns, root)) {
      if (scope.tables.includes(reference.table)) positions.add(reference.path);
    }
    const hosted: Array<{ path: string; id: string }> = [];
    for (const path of positions) {
      const id = Pointer.read(root, path);
      if (typeof id === "string" && owner(id) === undefined) hosted.push({ path, id });
    }
    if (hosted.length === 0) return root;
    const pending = new Set(hosted.map((position) => position.id));
    const localById = new Map<string, string>();
    for (const table of scope.tables) {
      if (pending.size === 0) break;
      for (const [convexId, { localId }] of await this.local(table)) {
        if (pending.delete(convexId)) localById.set(convexId, localId);
      }
    }
    let value = root;
    for (const position of hosted) {
      const localId = localById.get(position.id);
      if (localId === undefined) {
        const table = this.members.get(position.id);
        if (table === undefined) {
          throw new UnattributableIdError(
            `retained result carries an id no disclosure names, ${position.id} at ${position.path || "/"}`,
          );
        }
        throw new Error(
          `retained result references unmapped id ${table}/${position.id} at ${position.path || "/"}: storage invariant`,
        );
      }
      value = Pointer.write(value, position.path, localId);
    }
    return value;
  }

  // A row the store never received from the host, or has changed since, is a local edit worth
  // showing over the retained result.
  private async optimistic(id: string, mergeFields: MergeFieldsByTable): Promise<boolean> {
    const table = owner(id) ?? "";
    const { store } = this;
    const mapping = await store.id.read(table, id);
    if (mapping === undefined || mapping.mapping === "local") return true;
    const base = await store.doc.base?.read(table, id);
    if (base === undefined) return true;
    const current = await store.doc.read(table, id);
    const omitted = mergeFields.get(table) ?? [];
    return (await hashDocument(current ?? null, omitted)) !== (await hashDocument(base, omitted));
  }

  // A table's hosted ids by local id, read once per result: the mappings the store holds now.
  private local(table: string): Promise<LocalIds> {
    let loading = this.locals.get(table);
    if (loading === undefined) {
      loading = this.store.id.page.read(table).then((mappings) => {
        const reverse = new Map<string, { localId: string; deleted: boolean }>();
        for (const mapping of mappings) {
          if (mapping.mapping !== "mapped" && mapping.mapping !== "deleted") continue;
          if (mapping.convexId === undefined) continue;
          reverse.set(mapping.convexId, {
            localId: mapping.localId,
            deleted: mapping.mapping === "deleted",
          });
        }
        return reverse;
      });
      this.locals.set(table, loading);
    }
    return loading;
  }
}

function idPositions(root: unknown): Set<string> {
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
