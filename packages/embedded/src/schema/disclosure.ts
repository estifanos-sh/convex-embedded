import { EmbeddedInvariantError } from "../lib/error";
import { record } from "../lib/record";

/** One collaborative field a table declares, as a row handed to a handler carries it. */
export interface Declared {
  readonly field: string;
  /** A field the row may not hold at all, so whether it does is the store's to say. */
  readonly optional?: boolean;
}

/** One row the store holds, by id and creation time. */
export interface RowAt {
  readonly id: string;
  readonly time: number;
}

/** The store a run builds fields from on first read, on the calling thread. */
export interface Rows {
  /** The rows `at` names with `fields` built, in that order; a row gone since is left out. */
  read(
    table: string,
    at: readonly RowAt[],
    fields: readonly string[],
  ): readonly Record<string, unknown>[];
  /** Whether each row `ids` names holds each of `fields`, row by row in their order. */
  held(table: string, ids: readonly string[], fields: readonly string[]): readonly boolean[];
  /** Told each collaborative field the handler first reads, as the run's reads. */
  disclose?(table: string, field: string): void;
}

/** Rows handed to the handler together, from one read: a first read of a field builds it in all. */
export type Handed = object[];

/** A top-level key holding collaborative fields: the fields under it, and whether a row may lack it. */
interface Root {
  readonly key: string;
  readonly names: readonly string[];
  readonly optional: boolean;
}

/** A row handed out: what it was read as, and each collaborative key not yet read. */
interface Held {
  readonly table: string;
  readonly at: RowAt;
  readonly fields: Record<string, unknown>;
  /** Each key not yet read, with the fields under it. */
  readonly pending: Map<string, readonly string[]>;
  /** The rows it was handed with, itself among them. */
  readonly handed: Handed;
}

/**
 * The collaborative fields a replicated query reads, derived from its handler rather than
 * declared. Each row the handler receives carries its collaborative fields as accessors: the
 * first read of one records it as read and builds it, through `rows` unless the run built it
 * already, in every row handed with it, and from then on it is a plain data property. A field
 * the handler never reads is never built, and an edit of it never runs the query again. On the
 * device the handler runs once; a run asks to run again only when a search's store moved under
 * rows it had already handed out (`stale`). The deployment has no store to build from on the
 * calling thread (`rows`), so a first read of a field its run did not build ends the run, which
 * goes again with the field built: up to that read it reads what the first run read.
 */
export class Disclosure {
  readonly #built: ReadonlyMap<string, ReadonlySet<string>>;
  readonly #rows: Rows | undefined;
  readonly #read = new Map<string, Set<string>>();
  readonly #layouts = new WeakMap<readonly Declared[], readonly Root[]>();
  /** Each row handed out, by the object the handler received. */
  readonly #held = new WeakMap<object, Held>();
  /** The optional collaborative fields each stored row holds unbuilt, by the row as read. */
  readonly #holds = new WeakMap<object, ReadonlySet<string>>();
  /** Whether any row was handed out with accessors, so the result may hold one to settle. */
  #wrapped = false;
  #stale = false;

  constructor(built: ReadonlyMap<string, ReadonlySet<string>> = new Map(), rows?: Rows) {
    this.#built = built;
    this.#rows = rows;
  }

  /**
   * Runs `pass` with the fields `built` names already built and every other one built from `rows`
   * on first read, again only while a run read a search the store moved under; a pass that throws
   * after that threw on a read that was never whole. With no `rows` (the deployment) a pass ends
   * at its first read of a field it did not build, whether it threw there or its handler caught
   * that, and the next builds every field it read: each pass builds more, so the passes end.
   */
  static async run(
    pass: (disclosure: Disclosure) => Promise<unknown>,
    built: ReadonlyMap<string, ReadonlySet<string>> = new Map(),
    rows?: Rows,
  ): Promise<{ value: unknown; disclosure: Disclosure }> {
    let building = built;
    for (;;) {
      const disclosure = new Disclosure(building, rows);
      let value: unknown;
      try {
        const result = await pass(disclosure);
        value = disclosure.#wrapped ? disclosure.#settle(result) : result;
      } catch (error) {
        if (!disclosure.#stale) throw error;
      }
      if (!disclosure.#stale) return { value, disclosure };
      if (rows === undefined) building = Disclosure.#union(building, disclosure.#read);
    }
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

  /** The collaborative fields the handler read, by table. */
  get read(): ReadonlyMap<string, ReadonlySet<string>> {
    return this.#read;
  }

  /** The collaborative fields of `table` the handler read, sorted. */
  disclosed(table: string): string[] {
    return [...(this.#read.get(table) ?? [])].sort();
  }

  /**
   * `document` as the handler receives it: a plain object with the keys a row holding its fields
   * holds, each top-level key holding one of `declared`, `table`'s collaborative fields, an
   * accessor that records the fields under it as read and builds them on first read when the run
   * did not, in every row of `handed` that holds them unread; a row gone by then reads as the run
   * found it.
   */
  watch<T extends Record<string, unknown>>(
    table: string,
    document: T,
    declared: readonly Declared[],
    handed?: Handed,
  ): T;
  watch(
    table: string,
    fields: Record<string, unknown>,
    declared: readonly Declared[],
    handed: Handed = [],
  ): Record<string, unknown> {
    const id = fields._id;
    const time = fields._creationTime;
    if (declared.length === 0 || typeof id !== "string" || typeof time !== "number") return fields;
    const rows = this.#rows;
    const roots = this.#roots(declared);
    if (!this.#holds.has(fields)) this.holding(table, [fields], declared);
    const held = this.#holds.get(fields) ?? NONE;
    const pending = new Map<string, readonly string[]>();
    for (const { key, names, optional } of roots) {
      // The deployment answers every field a row declares, its kind's empty value until written.
      const holds =
        rows === undefined ||
        Object.hasOwn(fields, key) ||
        !optional ||
        names.some((field) => held.has(field));
      if (holds) pending.set(key, names);
    }
    const row: Record<string, unknown> = {};
    const place = (key: string): void => {
      if (!pending.has(key)) {
        row[key] = fields[key];
        return;
      }
      Object.defineProperty(row, key, {
        get: () => {
          this.#take(row, [key]);
          return row[key];
        },
        set: (value: unknown) => this.#give(row, key, value),
        enumerable: true,
        configurable: true,
      });
    };
    // A row the store builds holds its fields in name order, a collaborative one among the rest:
    // one the stored row lacks takes its place among the stored keys, which are in that order.
    const absent = [...pending.keys()].filter((key) => !Object.hasOwn(fields, key));
    let next = 0;
    for (const key of Object.keys(fields)) {
      for (; next < absent.length && (absent[next] ?? "") < key; next += 1)
        place(absent[next] ?? "");
      place(key);
    }
    for (; next < absent.length; next += 1) place(absent[next] ?? "");
    handed.push(row);
    this.#wrapped = true;
    this.#held.set(row, { table, at: { id, time }, fields, pending, handed });
    return row;
  }

  /**
   * Asks the store, in one read, which optional collaborative fields each of `documents` holds
   * that it does not carry: a row the run did not build holds none of its collaborative fields'
   * values, and a required one it always holds. A read hands every row it answered here before
   * it watches one, so the rows a read answered together cost one read of the store, not one a
   * row.
   */
  holding(
    table: string,
    documents: readonly Record<string, unknown>[],
    declared: readonly Declared[],
  ): void {
    const rows = this.#rows;
    if (rows === undefined || declared.length === 0) return;
    const roots = this.#roots(declared);
    const asked: Record<string, unknown>[] = [];
    const ids: string[] = [];
    const unsure = new Set<string>();
    for (const document of documents) {
      const id = document._id;
      if (typeof id !== "string" || this.#holds.has(document)) continue;
      const lacking = roots.filter(
        ({ key, optional }) => optional && !Object.hasOwn(document, key),
      );
      if (lacking.length === 0) continue;
      for (const { names } of lacking) for (const name of names) unsure.add(name);
      asked.push(document);
      ids.push(id);
    }
    if (asked.length === 0) return;
    const fields = [...unsure];
    const answer = rows.held(table, ids, fields);
    for (const [at, document] of asked.entries()) {
      this.#holds.set(
        document,
        new Set(fields.filter((_, index) => answer[at * fields.length + index] === true)),
      );
    }
  }

  /** Records `fields` of `table` read where the store read them for the handler, a filter's. */
  touch(table: string, fields: Iterable<string>): void {
    for (const field of fields) this.#mark(table, field);
  }

  /** A read the store moved under after the handler took some of it: the run goes again. */
  stale(): void {
    this.#stale = true;
  }

  /**
   * Reads `keys` of `row`, recording the fields under each as read and building, in one read of
   * the store, each in every row handed with it that holds it unread, when the run did not.
   */
  #take(row: object, keys: readonly string[]): void {
    const held = this.#held.get(row);
    if (held === undefined) return;
    const { table } = held;
    const wanted = keys.filter((key) => held.pending.has(key));
    const names = wanted.flatMap((key) => held.pending.get(key) ?? []);
    for (const field of names) this.#mark(table, field);
    const built = this.#built.get(table);
    const rows = this.#rows;
    // A field the run builds is in each row the store held it in; one it held unbuilt (the
    // device has not caught up on it) is asked for as the run had not built it.
    const prebuilt = names.every((field) => built?.has(field) === true);
    const carries = (state: Held): boolean =>
      prebuilt &&
      wanted.every((key) => !state.pending.has(key) || Object.hasOwn(state.fields, key));
    if (rows === undefined ? prebuilt : carries(held)) {
      for (const key of wanted) this.#give(row, key, held.fields[key]);
      return;
    }
    if (rows === undefined) {
      this.#stale = true;
      throw new EmbeddedInvariantError(`A run read ${table}.${names.join(", ")}, unbuilt.`);
    }
    const sharing = held.handed.flatMap((other) => {
      const state = this.#held.get(other);
      return state !== undefined && wanted.some((key) => state.pending.has(key)) && !carries(state)
        ? [{ other, state }]
        : [];
    });
    const found = rows.read(
      table,
      sharing.map(({ state }) => state.at),
      names,
    );
    const read = new Map(found.map((built) => [built._id, built]));
    for (const { other, state } of sharing) {
      const source = read.get(state.at.id) ?? state.fields;
      for (const key of wanted) if (state.pending.has(key)) this.#give(other, key, source[key]);
    }
  }

  /** `key` of a handed row as a plain data property holding `value`, read from then on. */
  #give(row: object, key: string, value: unknown): void {
    this.#held.get(row)?.pending.delete(key);
    Object.defineProperty(row, key, {
      value,
      writable: true,
      enumerable: true,
      configurable: true,
    });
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

  #mark(table: string, field: string): void {
    const read = this.#read.get(table) ?? new Set<string>();
    if (!read.has(field)) this.#rows?.disclose?.(table, field);
    read.add(field);
    this.#read.set(table, read);
  }

  /** The result as the handler's caller receives it: every row it carries read its fields. */
  settled(value: unknown): unknown {
    return this.#wrapped ? this.#settle(value) : value;
  }

  /**
   * The result as it leaves the handler: a row it returns reads every field it carries, and
   * stands as a plain copy of itself, so the result is plain data to serialize, clone, or post.
   */
  #settle(value: unknown): unknown {
    if (typeof value !== "object" || value === null) return value;
    const held = this.#held.get(value);
    if (held !== undefined) {
      this.#take(value, [...held.pending.keys()]);
      return { ...value };
    }
    if (Array.isArray(value)) {
      let copy: unknown[] | undefined;
      for (const [index, child] of value.entries()) {
        const settled = this.#settle(child);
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
    let copy: Record<string, unknown> | undefined;
    for (const [key, child] of Object.entries(fields)) {
      const settled = this.#settle(child);
      if (settled === child) continue;
      copy ??= { ...fields };
      copy[key] = settled;
    }
    return copy === undefined ? value : Object.isFrozen(value) ? Object.freeze(copy) : copy;
  }
}

const NONE: ReadonlySet<string> = new Set();

/** The top-level field a dotted path starts at. */
export function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}
