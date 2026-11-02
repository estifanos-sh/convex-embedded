import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { record } from "../lib/record";
import { pointerPart } from "./id";
import type {
  Again,
  Capability,
  Outlined,
  Returned,
} from "../../../../docs/spec/fields/disclosure.yaml";

/** One collaborative field a table declares, as a row handed to a handler carries it. */
export interface Declared {
  readonly field: string;
  /** A field the row may not hold at all, so whether it does is the store's to say. */
  readonly optional?: boolean;
}

/** The store a run builds fields from on first read, on the calling thread. */
export interface Rows {
  /**
   * The value of the top-level key holding `fields` in each row `ids` name, each created at its
   * time in `times`, with them built, by id; a row holding nothing under it is left out. Only the
   * row `read` names, the one the handler read, refuses a field the store lacks; another such row
   * is named `pending`.
   */
  read(
    table: string,
    ids: readonly string[],
    times: readonly number[],
    fields: readonly string[],
    read: string | undefined,
  ): { values: ReadonlyMap<string, unknown>; pending: ReadonlySet<string> };
  /** Told each collaborative field the handler first reads, as the run's reads. */
  disclose?(table: string, field: string): void;
}

/** `Capture.fill`: each row of `table` a run read, rendered again, by id. */
export type Fill = (table: string) => Promise<ReadonlyMap<string, Record<string, unknown>>>;

/** A top-level key holding collaborative fields: the fields under it, and whether a row may lack it. */
interface Root {
  readonly key: string;
  readonly names: readonly string[];
  readonly optional: boolean;
}

/**
 * The rows of one read, as they were read: their ids and creation times by index. A run's end
 * lets go of its rows (`Disclosure.close`): each row's accessors reach them, so the two would
 * otherwise stand in a cycle only a collection frees.
 */
interface Handed {
  readonly table: string;
  readonly rows: Record<string, unknown>[];
  readonly ids: string[];
  readonly times: number[];
}

export interface Unread {
  readonly path: string;
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  /** {@link Outlined} */
  readonly at?: string;
}

interface Place {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
}

/** A key of one read's rows not yet read. */
interface Waiting {
  readonly handed: Handed;
  readonly root: Root;
  /** The index in `handed` of each row holding the key unread. */
  rows: number[];
  /** What a row was read with under the key, by its index, where it carried one. */
  readonly carried: Map<number, unknown>;
  /** The rows the handler assigned the key before reading it, which keep what it assigned. */
  assigned: WeakSet<object> | undefined;
  /** Whether a read asked for every row: a row left pending is asked for again only when read. */
  asked: boolean;
}

/**
 * A key of one read's rows and the accessor each row holding it holds it as. Only the read's
 * hand-out keeps the two together: the accessor's functions reach the key, and nothing the key
 * holds reaches them, so no cycle outlives the run.
 */
interface Keyed {
  readonly waiting: Waiting;
  readonly accessor: PropertyDescriptor;
}

/**
 * The collaborative fields a replicated query reads, derived from its handler rather than
 * declared. Each row the handler receives carries its collaborative fields as accessors: the
 * first read of one records it as read, of the rows handed with it, and builds it, through `rows`
 * unless the run built it already, in every row handed with it whose store holds it, and from
 * then on it is a plain data property. A field
 * the handler never reads is never built, and an edit of it never runs the query again. On the
 * device the handler runs once; a run asks to run again only when a search's store moved under
 * rows it had already handed out (`stale`). The deployment has no store to build from on the
 * calling thread (`rows`), so a first read of a field its run did not build ends the run, which
 * goes again with the field built: up to that read it reads what the first run read.
 */
export class Disclosure {
  readonly #built: Map<string, Set<string>>;
  readonly #rows: Rows | undefined;
  readonly #fill: Fill | undefined;
  readonly #read = new Map<string, Set<string>>();
  /** {@link Capability} */
  readonly #rowRead = new Map<string, Map<string, Set<string>>>();
  readonly #layouts = new WeakMap<readonly Declared[], readonly Root[]>();
  readonly #data: PropertyDescriptor = {
    value: undefined,
    writable: true,
    enumerable: true,
    configurable: true,
  };
  /** Whether any row was handed out with accessors, so the result may hold one to settle. */
  #wrapped = false;
  #stale = false;
  readonly #handed: Handed[] = [];
  readonly #getters = new WeakMap<object, Waiting>();
  /** {@link Returned} */
  readonly #returning: Map<string, Set<string>> | undefined;
  readonly #returned: Unread[] = [];
  readonly #keys: Waiting[] = [];
  readonly #outlined: ReadonlyMap<string, ReadonlySet<string>>;
  readonly #whole = new Map<string, Set<string>>();
  readonly #lazies = new WeakMap<object, Unread>();

  constructor(
    built: ReadonlyMap<string, ReadonlySet<string>> = new Map(),
    rows?: Rows,
    returning?: ReadonlyMap<string, ReadonlySet<string>>,
    fill?: Fill,
    outlined: ReadonlyMap<string, ReadonlySet<string>> = new Map(),
  ) {
    this.#built = Disclosure.#union(new Map(), built);
    this.#rows = rows;
    this.#returning = returning === undefined ? undefined : Disclosure.#union(new Map(), returning);
    this.#fill = fill;
    this.#outlined = outlined;
  }

  /**
   * Runs `pass` with the fields `built` names already built and every other one built from `rows`
   * on first read, again only while a run read a search the store moved under; a pass that throws
   * after that threw on a read that was never whole. With no `rows` (the deployment) a pass ends
   * at its first read of a field it did not build, whether it threw there or its handler caught
   * that, and the next builds every field it read: each pass builds more, so the passes end; a
   * field only its result holds is built through `fill` ({@link Again}).
   */
  static async run(
    pass: (disclosure: Disclosure) => Promise<unknown>,
    built: ReadonlyMap<string, ReadonlySet<string>> = new Map(),
    rows?: Rows,
    returning?: ReadonlyMap<string, ReadonlySet<string>>,
    fill?: Fill,
    outlined: ReadonlyMap<string, ReadonlySet<string>> = new Map(),
  ): Promise<{ value: unknown; disclosure: Disclosure }> {
    let building = built;
    let disclosing = returning;
    let outlining = returning === undefined ? new Map<string, Set<string>>() : outlined;
    for (;;) {
      const disclosure = new Disclosure(building, rows, disclosing, fill, outlining);
      let value: unknown;
      try {
        const result = await pass(disclosure);
        value = disclosure.#wrapped ? await disclosure.#settled(result) : result;
      } catch (error) {
        if (!disclosure.#stale) throw error;
      }
      if (!disclosure.#stale) return { value, disclosure };
      if (rows === undefined) {
        const first = Disclosure.#minus(disclosure.#read, building);
        building = Disclosure.#union(disclosure.#built, disclosure.#read);
        outlining = Disclosure.#minus(
          disclosing === undefined ? outlining : Disclosure.#union(outlining, first),
          disclosure.#whole,
        );
      }
      disclosing = disclosure.#returning;
    }
  }

  /** {@link Again} */
  async #settled(result: unknown): Promise<unknown> {
    const fill = this.#fill;
    if (this.#rows !== undefined || fill === undefined) return this.#settle(result);
    const tables = new Set<string>();
    this.#survey(result, tables);
    for (const table of tables) {
      const rows = await fill(table);
      for (const waiting of this.#keys) {
        if (waiting.handed.table !== table) continue;
        for (const index of waiting.rows) {
          const row = rows.get(waiting.handed.ids[index] ?? "");
          if (row === undefined) {
            this.#stale = true;
            return undefined;
          }
          if (Object.hasOwn(row, waiting.root.key))
            waiting.carried.set(index, row[waiting.root.key]);
        }
      }
    }
    return this.#settle(result);
  }

  /** Builds, or returns ({@link Returned}), each unbuilt field settling `value` would read. */
  #survey(value: unknown, tables: Set<string>): void {
    if (typeof value !== "object" || value === null || this.#lazies.has(value)) return;
    if (Array.isArray(value)) {
      for (const child of value) this.#survey(child, tables);
      return;
    }
    const prototype: unknown = Object.getPrototypeOf(value);
    const fields = record(value);
    if (fields === undefined || (prototype !== Object.prototype && prototype !== null)) return;
    for (const key of Object.keys(fields)) {
      const get = Reflect.getOwnPropertyDescriptor(fields, key)?.get;
      const waiting = get === undefined ? undefined : this.#getters.get(get);
      if (waiting === undefined) {
        if (get === undefined) this.#survey(fields[key], tables);
        continue;
      }
      const { table } = waiting.handed;
      const { names } = waiting.root;
      const returns =
        this.#returning !== undefined &&
        typeof fields._id === "string" &&
        names.length === 1 &&
        names[0] === key;
      const into = returns ? this.#returning : this.#built;
      for (const field of names) {
        if (this.#built.get(table)?.has(field) === true) continue;
        if (this.#returning?.get(table)?.has(field) === true) continue;
        Disclosure.#hold(into, table, field);
        tables.add(table);
      }
    }
  }

  static #hold(this: void, into: Map<string, Set<string>>, table: string, field: string): void {
    const held = into.get(table) ?? new Set<string>();
    held.add(field);
    into.set(table, held);
  }

  static #minus(
    this: void,
    left: ReadonlyMap<string, ReadonlySet<string>>,
    right: ReadonlyMap<string, ReadonlySet<string>>,
  ): Map<string, Set<string>> {
    const out = new Map<string, Set<string>>();
    for (const [table, fields] of left) {
      const kept = [...fields].filter((field) => right.get(table)?.has(field) !== true);
      if (kept.length > 0) out.set(table, new Set(kept));
    }
    return out;
  }

  static #union(
    this: void,
    left: ReadonlyMap<string, ReadonlySet<string>>,
    right: ReadonlyMap<string, ReadonlySet<string>>,
  ): Map<string, Set<string>> {
    const out = new Map([...left].map(([table, fields]) => [table, new Set(fields)]));
    for (const [table, fields] of right)
      out.set(table, new Set([...(out.get(table) ?? []), ...fields]));
    return out;
  }

  /** The collaborative fields of `table` this run builds, sorted. */
  fields(table: string): string[] {
    return [...(this.#built.get(table) ?? [])].sort();
  }

  returning(table: string): string[] {
    return [...(this.#returning?.get(table) ?? [])].sort();
  }

  /** {@link Outlined} */
  outlined(table: string): string[] {
    return [...(this.#outlined.get(table) ?? [])].sort();
  }

  get outlines(): ReadonlyMap<string, ReadonlySet<string>> {
    return this.#outlined;
  }

  outline(place: Place, value: Value, lazy: readonly { at: string; list: boolean }[]): Value {
    let out = value;
    for (const { at, list } of lazy) {
      const touch = (): never => this.#touch(place);
      const stand = new Proxy<Value[] | Record<string, Value>>(list ? [] : {}, {
        get: (_, key) => (list && key === "then" ? undefined : touch()),
        set: touch,
        has: touch,
        deleteProperty: touch,
        ownKeys: touch,
        getOwnPropertyDescriptor: touch,
        defineProperty: touch,
        getPrototypeOf: touch,
        setPrototypeOf: touch,
        isExtensible: touch,
        preventExtensions: touch,
      });
      this.#lazies.set(stand, { ...place, path: "", at });
      if (at === "") out = stand;
      else {
        const holder = record(out);
        const key = at.slice(1).replaceAll("~1", "/").replaceAll("~0", "~");
        if (holder === undefined || !Object.hasOwn(holder, key))
          throw new EmbeddedInvariantError(`An outline of ${place.field} names no ${at}.`);
        holder[key] = stand;
      }
    }
    return out;
  }

  #touch({ table, field }: Place): never {
    Disclosure.#hold(this.#whole, table, field);
    this.#stale = true;
    throw new EmbeddedInvariantError(`A run read ${table}.${field} past its outline.`);
  }

  /** The collaborative fields the handler read, by table. */
  get read(): ReadonlyMap<string, ReadonlySet<string>> {
    return this.#read;
  }

  get returned(): readonly Unread[] {
    return this.#returned;
  }

  /** Whether the run goes again, so its pass reads no further ({@link Again}). */
  get rerun(): boolean {
    return this.#stale;
  }

  /** The collaborative fields of row `rowId` of `table` the handler read or returned, sorted. */
  disclosed(table: string, rowId: string): string[] {
    const fields = new Set(this.#rowRead.get(table)?.get(rowId));
    for (const returned of this.#returned)
      if (returned.table === table && returned.rowId === rowId) fields.add(returned.field);
    return [...fields].sort();
  }

  /**
   * Hands `documents`, the rows of one read, to the handler: in each, every top-level key holding
   * one of `declared`, `table`'s collaborative fields, becomes an accessor that records the fields
   * under it as read and builds them on first read when the run did not, in every row of
   * `documents` holding them unread; a row gone by then reads as the run found it. The rows
   * become the handler's: the caller hands over objects nothing else reads. On the device the
   * store answers `unbuilt` with the rows: each key a row holds unbuilt stands in it as `null`,
   * and `unbuilt` says which, row by row, each row's keys in name order; a key a row lacks it
   * does not hold. With none (the deployment) a row holds every key declared, one it lacks taking
   * its place in name order.
   */
  watch(
    table: string,
    documents: readonly unknown[],
    declared: readonly Declared[],
    unbuilt?: readonly unknown[],
  ): void {
    if (declared.length === 0) return;
    const roots = this.#roots(declared);
    const handed: Handed = { table, rows: [], ids: [], times: [] };
    this.#handed.push(handed);
    const waiting: (Keyed | undefined)[] = [];
    const present: Keyed[] = [];
    const missing: Keyed[] = [];
    for (let index = 0; index < documents.length; index += 1) {
      const row = record(documents[index]);
      const id = row?._id;
      const time = row?._creationTime;
      if (row === undefined || typeof id !== "string" || typeof time !== "number") continue;
      const at = handed.rows.length;
      present.length = 0;
      missing.length = 0;
      for (const [place, root] of roots.entries()) {
        const has = Object.hasOwn(row, root.key);
        if (!has && unbuilt !== undefined) continue;
        const key = (waiting[place] ??= this.#waiting(handed, root));
        key.waiting.rows.push(at);
        if (has && unbuilt?.[index * roots.length + place] !== true)
          key.waiting.carried.set(at, row[root.key]);
        (has ? present : missing).push(key);
      }
      if (present.length === 0 && missing.length === 0) continue;
      handed.rows.push(row);
      handed.ids.push(id);
      handed.times.push(time);
      if (missing.length > 0) Disclosure.#place(row, missing);
      for (const key of present) Object.defineProperty(row, key.waiting.root.key, key.accessor);
      this.#wrapped = true;
    }
  }

  /**
   * Gives `row` each key of `missing`, in name order, as its accessor, where a row holding the
   * field holds it: before the first of its keys that sorts after it. The keys from there on are
   * added again behind it, since an object enumerates its keys in the order they were added.
   */
  static #place(row: Record<string, unknown>, missing: readonly Keyed[]): void {
    const keys = Object.keys(row);
    const first = missing[0]?.waiting.root.key ?? "";
    let cut = 0;
    while (cut < keys.length && (keys[cut] ?? "") < first) cut += 1;
    const values: unknown[] = [];
    for (const key of keys.slice(cut)) {
      values.push(row[key]);
      Reflect.deleteProperty(row, key);
    }
    let next = 0;
    for (let at = cut; at <= keys.length; at += 1) {
      const key = keys[at];
      for (; next < missing.length; next += 1) {
        const keyed = missing[next];
        if (keyed === undefined || (key !== undefined && keyed.waiting.root.key > key)) break;
        Object.defineProperty(row, keyed.waiting.root.key, keyed.accessor);
      }
      if (key !== undefined) row[key] = values[at - cut];
    }
  }

  /** The key `root` of the rows of `handed`, unread, and the accessor they hold it as. */
  #waiting(handed: Handed, root: Root): Keyed {
    const take = (row: object): void => this.#take(waiting, row);
    const give = (row: object, value: unknown): void => this.#give(row, root.key, value);
    const waiting: Waiting = {
      handed,
      root,
      rows: [],
      carried: new Map(),
      assigned: undefined,
      asked: false,
    };
    this.#keys.push(waiting);
    const keyed: Keyed = {
      waiting,
      accessor: {
        get(this: object): unknown {
          take(this);
          // A getter copied onto another object would find itself there again; a row the read
          // did not reach still holds it.
          const own = Reflect.getOwnPropertyDescriptor(this, root.key);
          return own?.get === undefined ? Reflect.get(this, root.key) : undefined;
        },
        set(this: object, value: unknown) {
          (waiting.assigned ??= new WeakSet()).add(this);
          give(this, value);
        },
        enumerable: true,
        configurable: true,
      },
    };
    const getter: unknown = Reflect.getOwnPropertyDescriptor(keyed.accessor, "get")?.value;
    if (typeof getter === "function") this.#getters.set(getter, waiting);
    return keyed;
  }

  /**
   * Ends the run's hold on the rows it handed out. A row the handler kept past its run builds a
   * key it reads then alone, by its own `_id` and `_creationTime`.
   */
  close(): void {
    for (const handed of this.#handed) handed.rows.length = 0;
    this.#handed.length = 0;
    this.#keys.length = 0;
  }

  /** A read the store moved under after the handler took some of it: the run goes again. */
  stale(): void {
    this.#stale = true;
  }

  /**
   * Reads a key of one read's rows, recording the fields under it as read and building them, in
   * one read of the store, in every row holding it unread, when the run did not.
   */
  #take(waiting: Waiting, self: object): void {
    const { handed, root } = waiting;
    const { table } = handed;
    for (const field of root.names) this.#mark(table, field);
    const at = handed.rows.findIndex((row) => row === self);
    const own = record(self)?._id;
    const reader = at >= 0 ? handed.ids[at] : typeof own === "string" ? own : undefined;
    // A field the run builds is in each row the store held it in; one it held unbuilt (the
    // device has not caught up on it) is asked for as the run had not built it.
    const built = this.#built.get(table);
    const prebuilt = root.names.every((field) => built?.has(field) === true);
    const rows = this.#rows;
    if (rows === undefined && !prebuilt) {
      this.#stale = true;
      throw new EmbeddedInvariantError(`A run read ${table}.${root.names.join(", ")}, unbuilt.`);
    }
    const ids: string[] = [];
    const times: number[] = [];
    const unasked = new Set<number>();
    for (const index of waiting.rows) {
      const row = handed.rows[index];
      if (row === undefined || waiting.assigned?.has(row)) continue;
      const id = handed.ids[index] ?? "";
      if (rows === undefined) this.#markRow(table, id, root.names);
      if (prebuilt && waiting.carried.has(index)) continue;
      if (waiting.asked && id !== reader) {
        unasked.add(index);
        continue;
      }
      ids.push(id);
      times.push(handed.times[index] ?? 0);
    }
    waiting.asked = true;
    const kept = handed.rows.length === 0 ? record(self) : undefined;
    if (typeof kept?._id === "string" && typeof kept._creationTime === "number") {
      if (rows === undefined) this.#markRow(table, kept._id, root.names);
      ids.push(kept._id);
      times.push(kept._creationTime);
    }
    const { values: read, pending } =
      rows !== undefined && ids.length > 0
        ? rows.read(table, ids, times, root.names, reader)
        : Disclosure.#none;
    const left: number[] = [];
    for (const index of waiting.rows) {
      const row = handed.rows[index];
      if (row === undefined || waiting.assigned?.has(row)) continue;
      const id = handed.ids[index] ?? "";
      if (pending.has(id) || unasked.has(index)) left.push(index);
      else this.#give(row, root.key, read.has(id) ? read.get(id) : waiting.carried.get(index));
    }
    const id = kept?._id;
    if (kept !== undefined && typeof id === "string" && read.has(id))
      this.#give(kept, root.key, read.get(id));
    waiting.rows = left;
  }

  /** `key` of a handed row as a plain data property holding `value`, read from then on. */
  #give(row: object, key: string, value: unknown): void {
    const data = this.#data;
    data.value = value;
    Object.defineProperty(row, key, data);
    data.value = undefined;
  }

  /** `declared` grouped by the top-level key each field sits under, in key order, kept per table. */
  #roots(declared: readonly Declared[]): readonly Root[] {
    const known = this.#layouts.get(declared);
    if (known !== undefined) return known;
    const grouped = new Map<string, Declared[]>();
    for (const field of declared) {
      const under = grouped.get(root(field.field)) ?? [];
      under.push(field);
      grouped.set(root(field.field), under);
    }
    const roots = [...grouped]
      .map(([key, under]) => ({
        key,
        names: under.map(({ field }) => field),
        optional: under.every(({ optional }) => optional === true),
      }))
      .sort((left, right) => (left.key < right.key ? -1 : left.key > right.key ? 1 : 0));
    this.#layouts.set(declared, roots);
    return roots;
  }

  static readonly #none = { values: new Map<string, unknown>(), pending: new Set<string>() };

  #markRow(table: string, rowId: string, fields: readonly string[]): void {
    const rows = this.#rowRead.get(table) ?? new Map<string, Set<string>>();
    const read = rows.get(rowId) ?? new Set<string>();
    for (const field of fields) read.add(field);
    rows.set(rowId, read);
    this.#rowRead.set(table, rows);
  }

  #mark(table: string, field: string): void {
    const read = this.#read.get(table) ?? new Set<string>();
    if (!read.has(field)) this.#rows?.disclose?.(table, field);
    read.add(field);
    this.#read.set(table, read);
  }

  /**
   * The result as it leaves the handler: every field a row it returns carries read, so the
   * result is plain data to serialize, clone, or post.
   */
  #settle(value: unknown, path = ""): unknown {
    if (typeof value !== "object" || value === null) return value;
    const lazy = this.#lazies.get(value);
    if (lazy !== undefined) {
      this.#returned.push({ ...lazy, path });
      return null;
    }
    if (Array.isArray(value)) {
      let copy: unknown[] | undefined;
      for (const [index, child] of value.entries()) {
        const settled = this.#settle(child, `${path}/${index}`);
        if (settled === child) continue;
        copy ??= [...value];
        copy[index] = settled;
      }
      return copy === undefined ? value : Object.isFrozen(value) ? Object.freeze(copy) : copy;
    }
    const prototype: unknown = Object.getPrototypeOf(value);
    const fields = record(value);
    if (fields === undefined || (prototype !== Object.prototype && prototype !== null))
      return value;
    const keys = Object.keys(fields);
    const settled: unknown[] = [];
    let changed = false;
    for (const key of keys) {
      const at = `${path}/${pointerPart(key)}`;
      if (this.#unread(fields, key, at)) {
        settled.push(null);
        changed = true;
        continue;
      }
      const child = fields[key];
      const next = this.#settle(child, at);
      settled.push(next);
      if (next !== child) changed = true;
    }
    if (!changed) return value;
    const copy: Record<string, unknown> = {};
    keys.forEach((key, index) => {
      copy[key] = settled[index];
    });
    return Object.isFrozen(value) ? Object.freeze(copy) : copy;
  }

  #unread(row: Record<string, unknown>, key: string, path: string): boolean {
    const returning = this.#returning;
    if (returning === undefined) return false;
    const get = Reflect.getOwnPropertyDescriptor(row, key)?.get;
    const waiting = get === undefined ? undefined : this.#getters.get(get);
    const rowId = row._id;
    if (waiting === undefined || typeof rowId !== "string") return false;
    const { table } = waiting.handed;
    const { names } = waiting.root;
    if (names.length !== 1 || names[0] !== key) return false;
    if (this.#built.get(table)?.has(key) !== true && returning.get(table)?.has(key) !== true) {
      Disclosure.#hold(returning, table, key);
      this.#stale = true;
      return true;
    }
    this.#returned.push({ path, table, rowId, field: key });
    return true;
  }
}

/** The top-level field a dotted path starts at. */
export function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}
