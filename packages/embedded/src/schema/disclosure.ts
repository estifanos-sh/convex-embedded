import { compare } from "../lib/compare";
import { record } from "../lib/record";
import type {
  Accessors,
  Lazy,
  Released,
  Unbuilt,
} from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Accessors} */
export interface Declared {
  readonly field: string;
  readonly optional?: boolean;
}

/** {@link Unbuilt} */
export interface Rows {
  /** {@link Unbuilt} */
  read(
    table: string,
    ids: readonly string[],
    times: readonly number[],
    fields: readonly string[],
    read: string | undefined,
  ): { values: ReadonlyMap<string, unknown>; pending: ReadonlySet<string> };
  /** {@link Accessors} */
  disclose(table: string, field: string): void;
}

/** {@link Accessors} */
interface Root {
  readonly key: string;
  readonly names: readonly string[];
}

/** {@link Released} */
interface Handed {
  readonly table: string;
  readonly rows: Record<string, unknown>[];
  readonly ids: string[];
  readonly times: number[];
}

/** {@link Unbuilt} */
interface Unread {
  readonly handed: Handed;
  readonly root: Root;
  /** {@link Unbuilt} */
  rows: number[];
  /** {@link Accessors} */
  readonly carried: Map<number, unknown>;
  /** {@link Unbuilt} */
  assigned: WeakSet<object> | undefined;
  /** {@link Unbuilt} */
  asked: boolean;
}

/** {@link Accessors} {@link Lazy} {@link Unbuilt} */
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

  /** {@link Accessors} {@link Unbuilt} */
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
    const keyed: (Unread | undefined)[] = [];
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
        const key: Unread = keyed[place] ?? {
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

  #accessor(waiting: Unread): PropertyDescriptor {
    const { key } = waiting.root;
    const take = (row: object): void => this.#take(waiting, row);
    const give = (row: object, value: unknown): void => this.#give(row, key, value);
    return {
      get(this: object): unknown {
        take(this);
        // docs/spec/fields/disclosure.yaml, Accessors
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

  /** {@link Released} */
  close(): void {
    for (const handed of this.#handed) handed.rows.length = 0;
    this.#handed.length = 0;
  }

  /** {@link Accessors} */
  #take(waiting: Unread, self: object): void {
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

  /** {@link Accessors} */
  #give(row: object, key: string, value: unknown): void {
    const data = this.#data;
    data.value = value;
    Object.defineProperty(row, key, data);
    data.value = undefined;
  }

  /** {@link Accessors} */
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
      .sort((left, right) => compare(left.key, right.key));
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
