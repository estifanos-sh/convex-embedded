import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Inc, Key } from "./key";

export interface Entry {
  inc: Inc;
  version: number;
  chars: number;
}

export class Router {
  readonly #entries: Entry[];
  readonly #ranks = new Map<Inc, number>();

  constructor(entries: readonly Entry[]) {
    this.#entries = entries.map((entry) => ({ ...entry }));
    this.#entries.forEach((entry, rank) => this.#ranks.set(entry.inc, rank));
  }

  get entries(): readonly Entry[] {
    return this.#entries;
  }

  get first(): Inc | undefined {
    return this.#entries[0]?.inc;
  }

  holds(inc: Inc): boolean {
    return this.#ranks.has(inc);
  }

  rank(inc: Inc): number {
    const rank = this.#ranks.get(inc);
    if (rank === undefined)
      throw new EmbeddedInvariantError(`sequence: the router holds no incarnation ${inc}`);
    return rank;
  }

  entry(inc: Inc): Entry {
    const entry = this.#entries[this.rank(inc)];
    if (entry === undefined)
      throw new EmbeddedInvariantError(`sequence: the router holds no incarnation ${inc}`);
    return entry;
  }

  seat(made: ReadonlyMap<Inc, readonly Entry[]>): number {
    const first = this.#entries.findIndex((entry) => made.has(entry.inc));
    if (first < 0) {
      const [inc] = made.keys();
      if (inc === undefined) return 0;
      throw new EmbeddedInvariantError(`sequence: the router holds no incarnation ${inc}`);
    }
    const entries: Entry[] = [];
    let replaced = 0;
    const stack: Entry[] = [];
    for (const each of this.#entries) {
      stack.push(each);
      for (let entry = stack.pop(); entry !== undefined; entry = stack.pop()) {
        const parts = made.get(entry.inc);
        if (parts === undefined) {
          entries.push(entry);
          continue;
        }
        replaced += 1;
        this.#ranks.delete(entry.inc);
        for (let at = parts.length - 1; at >= 0; at--) {
          const part = parts[at];
          if (part !== undefined) stack.push({ ...part });
        }
      }
    }
    this.#entries.length = 0;
    for (const entry of entries) this.#entries.push(entry);
    if (replaced !== made.size)
      throw new EmbeddedInvariantError(
        "sequence: a re-key of an incarnation the router never held",
      );
    for (let rank = first; rank < this.#entries.length; rank++) {
      const entry = this.#entries[rank];
      if (entry !== undefined) this.#ranks.set(entry.inc, rank);
    }
    return this.#entries.length - first;
  }

  cmp(a: Key, b: Key): number {
    const x = a.inc;
    const y = b.inc;
    if (x !== undefined && y !== undefined && x !== y) return this.rank(x) - this.rank(y);
    return a.raw(b);
  }

  clone(): Router {
    return new Router(this.#entries);
  }

  write(out: Bytes): void {
    out.count(this.#entries.length);
    for (const entry of this.#entries) Router.entry(out, entry);
  }

  static entry(this: void, out: Bytes, entry: Entry): void {
    out.u32(entry.inc);
    out.u32(entry.version);
    out.u32(entry.chars);
  }

  static read(this: void, reader: Reader): Router {
    const count = reader.count();
    const entries: Entry[] = [];
    for (let at = 0; at < count; at++)
      entries.push({ inc: reader.u32(), version: reader.u32(), chars: reader.u32() });
    return new Router(entries);
  }
}
