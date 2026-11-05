import { record } from "../lib/record";
import type { Accessors, Lazy } from "../../../../docs/spec/fields/disclosure.yaml";

/** One collaborative field a table declares, as a row handed to a handler carries it. */
export interface Declared {
  readonly field: string;
  readonly optional?: boolean;
}

/** The store a run reads a stripped field from on first read, on the calling thread. */
export interface Rows {
  /**
   * The value of the top-level key holding `fields` in each row `ids` name, each created at its
   * time in `times`, by id; a row holding nothing under it is left out. Only the row `read` names,
   * the one the handler read, refuses a field the store lacks; another such row is named `pending`.
   */
  read(
    table: string,
    ids: readonly string[],
    times: readonly number[],
    fields: readonly string[],
    read: string | undefined,
  ): { values: ReadonlyMap<string, unknown>; pending: ReadonlySet<string> };
  /** Told each collaborative field the handler first reads, as the run's reads. */
  disclose(table: string, field: string): void;
}

/** A top-level key holding collaborative fields, and the fields under it. */
interface Root {
  readonly key: string;
  readonly names: readonly string[];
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
 * The collaborative fields a query reads, derived from its handler rather than declared
 * ({@link Accessors}, {@link Lazy}). Each row the handler receives holds its collaborative keys as
 * accessors: the first read of one records it as read, of the rows handed with it, and from then
 * on it is a plain data property holding what the row carried, so an edit of a field the handler
 * never reads never runs the query again. A key the row does not hold because a page stripped it
 * is asked of the store, which refuses the row the handler read.
 */
export class Disclosure {
  readonly #rows: Rows;
  readonly #read = new Map<string, Set<string>>();
  readonly #layouts = new WeakMap<readonly Declared[], readonly Root[]>();
  readonly #data: PropertyDescriptor = {
    value: undefined,
    writable: true,
    enumerable: true,
    configurable: true,
  };
  readonly #handed: Handed[] = [];

  constructor(rows: Rows) {
    this.#rows = rows;
  }

  /**
   * Hands `documents`, the rows of one read, to the handler: in each, every top-level key holding
   * one of `declared` becomes an accessor. The rows become the handler's: the caller hands over
   * objects nothing else reads. `unbuilt` says which keys a page stripped, each standing in its row
   * as `null`, row by row, each row's keys in name order; a key a row lacks it does not hold.
   */
  watch(
    table: string,
    documents: readonly unknown[],
    declared: readonly Declared[],
    unbuilt: readonly unknown[],
  ): void {
    if (declared.length === 0) return;
    const roots = this.#roots(declared);
    const handed: Handed = { table, rows: [], ids: [], times: [] };
    this.#handed.push(handed);
    const waiting: (PropertyDescriptor | undefined)[] = [];
    const keyed: (Waiting | undefined)[] = [];
    for (let index = 0; index < documents.length; index += 1) {
      const row = record(documents[index]);
      const id = row?._id;
      const time = row?._creationTime;
      if (row === undefined || typeof id !== "string" || typeof time !== "number") continue;
      const at = handed.rows.length;
      let held = false;
      for (const [place, root] of roots.entries()) {
        if (!Object.hasOwn(row, root.key)) continue;
        held = true;
        const key: Waiting = keyed[place] ?? {
          handed,
          root,
          rows: [],
          carried: new Map(),
          assigned: undefined,
          asked: false,
        };
        keyed[place] = key;
        key.rows.push(at);
        if (unbuilt[index * roots.length + place] !== true) key.carried.set(at, row[root.key]);
        Object.defineProperty(row, root.key, (waiting[place] ??= this.#accessor(key)));
      }
      if (!held) continue;
      handed.rows.push(row);
      handed.ids.push(id);
      handed.times.push(time);
    }
  }

  #accessor(waiting: Waiting): PropertyDescriptor {
    const { key } = waiting.root;
    const take = (row: object): void => this.#take(waiting, row);
    const give = (row: object, value: unknown): void => this.#give(row, key, value);
    return {
      get(this: object): unknown {
        take(this);
        // A getter copied onto another object would find itself there again; a row the read
        // did not reach still holds it.
        const own = Reflect.getOwnPropertyDescriptor(this, key);
        return own?.get === undefined ? Reflect.get(this, key) : undefined;
      },
      set(this: object, value: unknown) {
        (waiting.assigned ??= new WeakSet()).add(this);
        give(this, value);
      },
      enumerable: true,
      configurable: true,
    };
  }

  /**
   * Ends the run's hold on the rows it handed out. A row the handler kept past its run reads a
   * key it reads then alone, by its own `_id` and `_creationTime`.
   */
  close(): void {
    for (const handed of this.#handed) handed.rows.length = 0;
    this.#handed.length = 0;
  }

  /** Reads a key of one read's rows, recording the fields under it as read. */
  #take(waiting: Waiting, self: object): void {
    const { handed, root } = waiting;
    const { table } = handed;
    for (const field of root.names) this.#mark(table, field);
    const at = handed.rows.findIndex((row) => row === self);
    const own = record(self)?._id;
    const reader = at >= 0 ? handed.ids[at] : typeof own === "string" ? own : undefined;
    const ids: string[] = [];
    const times: number[] = [];
    const unasked = new Set<number>();
    for (const index of waiting.rows) {
      const row = handed.rows[index];
      if (row === undefined || waiting.assigned?.has(row) || waiting.carried.has(index)) continue;
      const id = handed.ids[index] ?? "";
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
      ids.push(kept._id);
      times.push(kept._creationTime);
    }
    const { values: read, pending } =
      ids.length > 0 ? this.#rows.read(table, ids, times, root.names, reader) : Disclosure.#none;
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
    const grouped = new Map<string, string[]>();
    for (const { field } of declared) {
      const under = grouped.get(root(field)) ?? [];
      under.push(field);
      grouped.set(root(field), under);
    }
    const roots = [...grouped]
      .map(([key, names]) => ({ key, names }))
      .sort((left, right) => (left.key < right.key ? -1 : left.key > right.key ? 1 : 0));
    this.#layouts.set(declared, roots);
    return roots;
  }

  static readonly #none = { values: new Map<string, unknown>(), pending: new Set<string>() };

  #mark(table: string, field: string): void {
    const read = this.#read.get(table) ?? new Set<string>();
    if (!read.has(field)) this.#rows.disclose(table, field);
    read.add(field);
    this.#read.set(table, read);
  }
}

export function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}
