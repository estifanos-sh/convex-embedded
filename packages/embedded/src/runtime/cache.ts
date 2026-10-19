import type { Paths } from "./paths";
import type { StoreBinding } from "../storage/binding";
import { record } from "../lib/record";
import { Pointer } from "../lib/pointer";
import type { ResultEntry, ResultRow } from "../storage/types";
import { pointerPart, type Walk } from "../schema/id";
import { Value } from "./value";
import { owner } from "./doc";
import { EmbeddedInvariantError } from "../lib/error";

export type MergeFieldsByTable = ReadonlyMap<string, Paths>;

type LocalId = { localId: string; deleted: boolean } | undefined;

export class UnattributableIdError extends Error {}

/** One retained hosted result: its skeleton, the rows it references, and how they map locally. */
export class Retained {
  readonly rows: readonly ResultRow[];
  private readonly members = new Map<string, string>();
  private readonly locals = new Map<string, Promise<LocalId>>();
  private readonly skeleton: unknown;

  constructor(
    readonly entry: ResultEntry,
    private readonly store: StoreBinding,
  ) {
    for (const member of entry.members) {
      if (this.members.has(member.rowId)) {
        throw new EmbeddedInvariantError(
          `retained result paths has duplicate member ${member.rowId}`,
        );
      }
      this.members.set(member.rowId, member.table);
    }
    this.skeleton = entry.skeleton;
    this.rows = entry.rows;
  }

  /**
   * The hosted result with every referenced row and id translated to its local counterpart,
   * written into a copy of the skeleton, which the entry keeps as the store answered it, and every
   * collaborative value it names read from the field store at the seq it names: `undefined` while
   * the store holds one of those fields at another seq.
   */
  async reconstruct(scope: {
    tables: readonly string[];
    returns: Walk;
  }): Promise<{ value: unknown } | undefined> {
    // Every mapping is asked for at once, and every row read in one batch from one snapshot.
    const locals = await Promise.all(this.rows.map((row) => this.local(row.table, row.rowId)));
    const reads = this.rows.map((row, index) => {
      const localId = locals[index]?.localId;
      if (localId === undefined) {
        throw new EmbeddedInvariantError(
          `retained result references unmapped row ${row.table}/${row.rowId}: storage invariant`,
        );
      }
      return { kind: "doc" as const, table: row.table, id: localId };
    });
    const answers = reads.length === 0 ? [] : await this.store.doc.batch.read(reads);
    const documents = await Promise.all(
      reads.map(async (read, index) => {
        const answer = answers[index];
        if (answer === undefined || answer.kind === "error") {
          throw (
            answer?.error ?? new EmbeddedInvariantError("document batch answered too few reads")
          );
        }
        const current =
          (answer.kind === "doc" ? answer.doc : undefined) ??
          (await this.store.doc.base.read(read.table, read.id));
        if (current === undefined) {
          throw new EmbeddedInvariantError(
            `retained result references absent non-dirty-deleted row ${read.table}/${read.id}: storage invariant`,
          );
        }
        return current;
      }),
    );
    let root = Value.clone(this.skeleton);
    for (const [index, row] of this.rows.entries())
      root = Pointer.write(root, row.path, documents[index]);
    const fields = this.entry.fields;
    const named = await Promise.all(
      fields.map(async (field) => {
        const localId = (await this.local(field.table, field.rowId))?.localId;
        return localId === undefined
          ? undefined
          : await this.store.field.read(field.table, localId, field.field, field.seq);
      }),
    );
    for (const [index, field] of fields.entries()) {
      const value = named[index];
      if (value === undefined) return undefined;
      root = Pointer.write(root, field.path, Pointer.read(value, field.at));
    }
    return { value: await this.localizeIds(root, scope) };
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
    const locals = await Promise.all(this.rows.map((row) => this.local(row.table, row.rowId)));
    for (const local of locals) {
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

  /**
   * Each hosted id is localized through the one table that names it: the `v.id` its validator
   * path declares, else the table of the page member it is. An id neither names is one no
   * disclosure attributes, so no mapping is probed for it.
   */
  private async localizeIds(
    root: unknown,
    scope: { tables: readonly string[]; returns: Walk },
  ): Promise<unknown> {
    const replicated = new Set(scope.tables);
    const positions = new Map<string, string | undefined>();
    for (const path of idPositions(root)) positions.set(path, undefined);
    for (const reference of scope.returns.references(root)) {
      const typed = reference.tables.filter((table) => replicated.has(table));
      if (typed.length === 1) positions.set(reference.path, typed[0]);
    }
    const named = [...positions].flatMap(([path, typed]) => {
      const id = Pointer.read(root, path);
      if (typeof id !== "string" || owner(id) !== undefined) return [];
      const member = this.members.get(id);
      const table = typed ?? (member !== undefined && replicated.has(member) ? member : undefined);
      return [
        {
          path,
          id,
          member,
          local: table === undefined ? Promise.resolve(undefined) : this.local(table, id),
        },
      ];
    });
    const locals = await Promise.all(named.map(({ local }) => local));
    let value = root;
    for (const [index, { path, id, member }] of named.entries()) {
      const localId = locals[index]?.localId;
      if (localId === undefined) {
        if (member === undefined) {
          throw new UnattributableIdError(
            `retained result carries an id no disclosure names, ${id} at ${path || "/"}`,
          );
        }
        throw new EmbeddedInvariantError(
          `retained result references unmapped id ${member}/${id} at ${path || "/"}: storage invariant`,
        );
      }
      value = Pointer.write(value, path, localId);
    }
    return value;
  }

  // A row the store never received from the host, or has changed since, is a local edit worth
  // showing over the retained result.
  private async optimistic(id: string, mergeFields: MergeFieldsByTable): Promise<boolean> {
    // A list item's or tree node's `_id` names no table, and so no row.
    const table = owner(id);
    if (table === undefined) return false;
    const { store } = this;
    const mapping = await store.id.read(table, id);
    if (mapping === undefined || mapping.mapping === "local") return true;
    const base = await store.doc.base.read(table, id);
    if (base === undefined) return true;
    // The comparison omits every collaborative field, so none is built.
    const [current] = await store.doc.read(table, [id], []);
    if (current === undefined) return true;
    return !plainEqual(current, base, mergeFields.get(table), true);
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
  omitted: Paths | undefined,
  top: boolean,
): boolean {
  const keys = new Set([...Object.keys(left), ...Object.keys(right)]);
  for (const key of keys) {
    if (top && (key === "_id" || key === "_creationTime")) continue;
    const below = omitted?.child(key);
    if (below?.field !== undefined) continue;
    const [a, b] = [left[key], right[key]];
    if (below !== undefined) {
      const [nestedLeft, nestedRight] = [Value.plain(a), Value.plain(b)];
      if (nestedLeft !== undefined && nestedRight !== undefined) {
        if (!plainEqual(nestedLeft, nestedRight, below, false)) return false;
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
