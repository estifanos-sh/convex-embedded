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
