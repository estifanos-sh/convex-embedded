import { record, text } from "../lib/record";
import { Pointer } from "../lib/pointer";
import type { ResultEntry, RuntimeStorageReader } from "../storage/types";
import { pointerPart, validatorIdReferences } from "../schema/id";
import { Value } from "./value";
import { owner } from "./doc";
import { EmbeddedInvariantError } from "../lib/error";

export type MergeFieldsByTable = ReadonlyMap<string, ReadonlySet<string>>;

type LocalId = { localId: string; deleted: boolean } | undefined;

export class UnattributableIdError extends Error {}

function fields(value: unknown, name: string): Record<string, unknown> {
  const found = record(value);
  if (found === undefined) throw new EmbeddedInvariantError(`${name} must be an object`);
  return found;
}

function string(value: unknown, name: string): string {
  const found = text(value);
  if (found === undefined) throw new EmbeddedInvariantError(`${name} must be a string`);
  return found;
}

/** One retained hosted result: its skeleton, the rows it references, and how they map locally. */
export class Retained {
  readonly rows: Array<{ path: string; table: string; rowId: string }>;
  private readonly members = new Map<string, string>();
  private readonly locals = new Map<string, Promise<LocalId>>();
  private readonly skeleton: unknown;

  constructor(
    readonly entry: ResultEntry,
    private readonly store: RuntimeStorageReader,
  ) {
    const paths = fields(
      Value.parse(new TextDecoder().decode(entry.paths)),
      "retained result paths",
    );
    if (!Array.isArray(paths.rows))
      throw new EmbeddedInvariantError("retained result paths.rows must be an array");
    if (!Array.isArray(paths.members)) {
      throw new EmbeddedInvariantError("retained result paths.members must be an array");
    }
    for (const entry of paths.members) {
      const member = fields(entry, "retained result paths.members entry");
      const table = string(member.table, "retained result paths.members entry.table");
      const rowId = string(member.rowId, "retained result paths.members entry.rowId");
      if (this.members.has(rowId)) {
        throw new EmbeddedInvariantError(`retained result paths has duplicate member ${rowId}`);
      }
      this.members.set(rowId, table);
    }
    this.skeleton = Value.convex(Value.parse(new TextDecoder().decode(entry.skeleton)));
    this.rows = paths.rows.map((entry) => {
      const row = fields(entry, "retained result paths.rows entry");
      return {
        path: string(row.path, "retained result paths.rows entry.path"),
        table: string(row.table, "retained result paths.rows entry.table"),
        rowId: string(row.rowId, "retained result paths.rows entry.rowId"),
      };
    });
  }

  /**
   * The hosted result with every referenced row and id translated to its local counterpart,
   * written into the skeleton in place: a result is reconstructed once.
   */
  async reconstruct(scope: { tables: readonly string[]; returns?: unknown }): Promise<unknown> {
    let root = this.skeleton;
    for (const row of this.rows) {
      const localId = (await this.local(row.table, row.rowId))?.localId;
      if (localId === undefined) {
        throw new EmbeddedInvariantError(
          `retained result references unmapped row ${row.table}/${row.rowId}: storage invariant`,
        );
      }
      const current =
        (await this.store.doc.read(row.table, localId)) ??
        (await this.store.doc.base?.read(row.table, localId));
      if (current === undefined) {
        throw new EmbeddedInvariantError(
          `retained result references absent non-dirty-deleted row ${row.table}/${localId}: storage invariant`,
        );
      }
      root = Pointer.write(root, row.path, current);
    }
    return await this.localizeIds(root, scope);
  }

  /**
   * Whether this result is served over the local evaluation that read with `authority` and
   * produced `outputIds`: a read the local store could not answer defers to it; otherwise the
   * local evaluation stands when a covered result agrees with it row for row, or when an
   * uncovered one shows no local optimistic edit worth keeping. `covered` is whether every id the
   * skeleton names is one of its rows.
   */
  async stands(
    authority: ReadAuthority,
    outputIds: ReadonlySet<string>,
    mergeFields: MergeFieldsByTable,
  ): Promise<{ retained: boolean; covered: boolean }> {
    const members = new Set<string>();
    const deleted = new Set<string>();
    let unmapped = 0;
    for (const row of this.rows) {
      const local = await this.local(row.table, row.rowId);
      if (local === undefined) {
        unmapped += 1;
        continue;
      }
      members.add(local.localId);
      if (local.deleted) deleted.add(local.localId);
    }
    const paths = new Set(this.rows.map((row) => row.path));
    const covered = !uncoveredId(this.skeleton, "", paths);
    const agrees = async (): Promise<boolean> => {
      if (!covered) {
        if (deleted.size > 0) return true;
        for (const id of outputIds) if (await this.optimistic(id, mergeFields)) return true;
        return false;
      }
      if (unmapped > 0) return false;
      for (const member of members) {
        if (!outputIds.has(member) && !(await this.optimistic(member, mergeFields))) return false;
      }
      for (const id of outputIds) {
        if (!members.has(id) && !(await this.optimistic(id, mergeFields))) return false;
      }
      return true;
    };
    const foreign = authority.foreign || [...authority.misses].some((id) => !deleted.has(id));
    return { retained: foreign || !(await agrees()), covered: members.size > 0 && covered };
  }

  private async localizeIds(
    root: unknown,
    scope: { tables: readonly string[]; returns?: unknown },
  ): Promise<unknown> {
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
    const localById = new Map<string, string>();
    for (const { id } of hosted) {
      if (localById.has(id)) continue;
      for (const table of scope.tables) {
        const local = await this.local(table, id);
        if (local === undefined) continue;
        localById.set(id, local.localId);
        break;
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
        throw new EmbeddedInvariantError(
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
    // The comparison omits every collaborative field, so none is built.
    const current = await store.doc.read(table, id, []);
    if (current === undefined) return true;
    const omitted = [...(mergeFields.get(table) ?? [])].map((field) => field.split("."));
    return !plainEqual(current, base, omitted, true);
  }

  // The local row a hosted id names, read once per result: the mapping the store holds now.
  private local(table: string, convexId: string): Promise<LocalId> {
    const key = `${table}\0${convexId}`;
    let loading = this.locals.get(key);
    if (loading === undefined) {
      loading = this.store.id.hosted
        .read(table, convexId)
        .then((mapping) =>
          mapping === undefined || (mapping.mapping !== "mapped" && mapping.mapping !== "deleted")
            ? undefined
            : { localId: mapping.localId, deleted: mapping.mapping === "deleted" },
        );
      this.locals.set(key, loading);
    }
    return loading;
  }
}

/** Whether two rows hold the same values, leaving out the `omitted` paths and, at the top, the system fields. */
function plainEqual(
  left: Record<string, unknown>,
  right: Record<string, unknown>,
  omitted: readonly (readonly string[])[],
  top: boolean,
): boolean {
  const keys = new Set([...Object.keys(left), ...Object.keys(right)]);
  for (const key of keys) {
    if (top && (key === "_id" || key === "_creationTime")) continue;
    const below = omitted.filter(([head]) => head === key);
    if (below.some((path) => path.length === 1)) continue;
    const [a, b] = [left[key], right[key]];
    if (below.length > 0) {
      const [nestedLeft, nestedRight] = [Value.plain(a), Value.plain(b)];
      if (nestedLeft !== undefined && nestedRight !== undefined) {
        const tails = below.map(([, ...tail]) => tail);
        if (!plainEqual(nestedLeft, nestedRight, tails, false)) return false;
        continue;
      }
    }
    if (!Value.equal(a, b)) return false;
  }
  return true;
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
