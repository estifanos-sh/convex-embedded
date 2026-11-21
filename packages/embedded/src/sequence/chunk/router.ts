/**
 * A container's router: its standing incarnations in key order, one entry a chunk. Keys carry
 * only their incarnation, and the router alone holds the order between incarnations
 * (k4fix.md, fix 4). A re-key seats the incarnations it made where the one it replaced stood.
 * Entries are replaced in place and never removed, so the first entry stands for good: a view
 * that holds no keyed char mints there (wmint.md, rule 4; spikes-review F7).
 * `crates/sequence/src/chunk/router.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Inc, Key } from "./key";

/** One chunk as its router names it: its incarnation, the fold that last wrote it, and the chars
 * it holds. */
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

  /** The incarnation a view holding no keyed char mints in. */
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

  /** Every re-key a fold's finish made, in one pass: each incarnation `made` names replaced where
   * it stood by the ones made from it, a made one replaced again in turn. Seating once a finish
   * costs the entries once, as writing the router does, however many chunks it cut. Answers the
   * ranks it wrote. */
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

  /** Two whole keys: by their incarnations' places here, then element by element. */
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
