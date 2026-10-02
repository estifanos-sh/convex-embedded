import { record } from "../lib/record";

/**
 * The collaborative fields a replicated query reads, derived from its handler rather than
 * declared. A run builds the fields its disclosure names and hands every row through `watch`,
 * which records each collaborative field the handler reads of it, reading the row's keys
 * included; a read of a field the run did not build marks it missed, so its outcome stands on a
 * field that was never built and the query runs again building every field the last run read.
 * The run that misses nothing discloses exactly what its handler read, by the same rule on the
 * device and on the deployment: a field it never reads is never built, and an edit of it never
 * runs the query again.
 */
export class Disclosure {
  readonly #built: ReadonlyMap<string, ReadonlySet<string>>;
  readonly #read = new Map<string, Set<string>>();
  /** Each watched row: what it wraps, and the fields that returning it reads. */
  readonly #rows = new WeakMap<
    object,
    { target: object; table: string; declared: readonly string[] }
  >();
  #missed = false;

  /**
   * `bare` is a run that only counts rows: a field it reads stands empty, unbuilt, and is never
   * missed.
   */
  constructor(
    built: ReadonlyMap<string, ReadonlySet<string>> = new Map(),
    readonly bare = false,
  ) {
    this.#built = built;
  }

  /**
   * Runs `pass` until a run misses no field, each with the fields the last one read. A pass that
   * throws after a miss threw on a field that was never built, so only a run that missed nothing
   * answers with its own outcome.
   */
  static async run(
    pass: (disclosure: Disclosure) => Promise<unknown>,
    bare = false,
  ): Promise<{ value: unknown; disclosure: Disclosure }> {
    let disclosure = new Disclosure(new Map(), bare);
    for (;;) {
      let value: unknown;
      try {
        value = disclosure.#settle(await pass(disclosure));
      } catch (error) {
        if (!disclosure.#missed) throw error;
        disclosure = disclosure.#next();
        continue;
      }
      if (!disclosure.#missed) return { value, disclosure };
      disclosure = disclosure.#next();
    }
  }

  /** The collaborative fields of `table` this run builds, sorted. */
  fields(table: string): string[] {
    return this.bare ? [] : [...(this.#built.get(table) ?? [])].sort();
  }

  /** The collaborative fields of `table` the handler read, sorted. */
  disclosed(table: string): string[] {
    return [...(this.#read.get(table) ?? [])].sort();
  }

  /** Whether the handler read no collaborative field at all. */
  get empty(): boolean {
    return this.#read.size === 0;
  }

  /** Whether the handler read a field this run did not build. */
  get missed(): boolean {
    return this.#missed;
  }

  /** `document` recording each of `declared`, `table`'s collaborative fields, the handler reads. */
  watch<T extends object>(table: string, document: T, declared: readonly string[]): T {
    if (declared.length === 0) return document;
    const mark = (property: PropertyKey): void => {
      if (typeof property !== "string") return;
      for (const field of declared) if (root(field) === property) this.#mark(table, field);
    };
    const watched = new Proxy(document, {
      get(target, property, receiver) {
        mark(property);
        return Reflect.get(target, property, receiver);
      },
      has(target, property) {
        mark(property);
        return Reflect.has(target, property);
      },
      getOwnPropertyDescriptor(target, property) {
        mark(property);
        return Reflect.getOwnPropertyDescriptor(target, property);
      },
      // Enumerating the row's keys reads every field it could hold.
      ownKeys: (target) => {
        for (const field of declared) this.#mark(table, field);
        return Reflect.ownKeys(target);
      },
    });
    this.#rows.set(watched, { target: document, table, declared });
    return watched;
  }

  #mark(table: string, field: string): void {
    const read = this.#read.get(table) ?? new Set<string>();
    read.add(field);
    this.#read.set(table, read);
    if (!this.bare && this.#built.get(table)?.has(field) !== true) this.#missed = true;
  }

  #next(): Disclosure {
    const built = new Map<string, Set<string>>();
    for (const [table, fields] of [...this.#built, ...this.#read]) {
      built.set(table, new Set([...(built.get(table) ?? []), ...fields]));
    }
    return new Disclosure(built, this.bare);
  }

  /**
   * The result as it leaves the handler: a row it returns reads every field it carries, and
   * stands as the row itself, so the result is plain data to serialize, clone, or post.
   */
  #settle(value: unknown): unknown {
    if (typeof value !== "object" || value === null) return value;
    const row = this.#rows.get(value);
    if (row !== undefined) {
      for (const field of row.declared) this.#mark(row.table, field);
      return row.target;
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

/** The top-level field a dotted path starts at. */
export function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}
