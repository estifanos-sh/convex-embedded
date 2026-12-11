import { record } from "../lib/record";
import type { Layout, Root } from "./layout";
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

/** {@link Released} */
interface Handed {
  readonly table: string;
  readonly rows: object[];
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
    layout: Layout,
    unbuilt: readonly unknown[],
  ): void {
    const { roots } = layout;
    if (roots.length === 0) return;
    const handed: Handed = { table, rows: [], ids: [], times: [] };
    this.#handed.push(handed);
    const waiting: PropertyDescriptor[] = [];
    const keyed: (Unread | undefined)[] = [];
    for (let index = 0; index < documents.length; index += 1) {
      const row = documents[index];
      if (typeof row !== "object" || row === null || Array.isArray(row)) continue;
      const id: unknown = Reflect.get(row, "_id");
      const time: unknown = Reflect.get(row, "_creationTime");
      if (typeof id !== "string" || typeof time !== "number") continue;
      const at = handed.rows.length;
      let held = false;
      for (let place = 0; place < roots.length; place += 1) {
        const root = roots[place];
        if (root === undefined || !Object.hasOwn(row, root.key)) continue;
        held = true;
        let key = keyed[place];
        if (key === undefined) {
          key = { handed, root, rows: [], carried: new Map(), assigned: undefined, asked: false };
          keyed[place] = key;
          waiting[place] = this.#accessor(key);
        }
        key.rows.push(at);
        if (unbuilt[index * roots.length + place] !== true)
          key.carried.set(at, Reflect.get(row, root.key));
        Object.defineProperty(row, root.key, waiting[place]);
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
    const at = handed.rows.indexOf(self);
    const own = record(self)?._id;
    const reader = at >= 0 ? handed.ids[at] : typeof own === "string" ? own : undefined;
    const ids: string[] = [];
    const times: number[] = [];
    const unasked = new Set<number>();
    const { rows } = waiting;
    for (let place = 0; place < rows.length; place += 1) {
      const index = rows[place];
      const row = index === undefined ? undefined : handed.rows[index];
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
    for (let place = 0; place < rows.length; place += 1) {
      const index = rows[place];
      const row = index === undefined ? undefined : handed.rows[index];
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
