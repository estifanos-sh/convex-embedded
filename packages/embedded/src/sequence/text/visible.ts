/**
 * The visible identity-bearing state of a text field (protocol §2.5): runs of id-consecutive
 * scalars, cut into leaves of at most 256 at every clock that is a multiple of 256, which
 * `pages.ts` groups into content-defined pages hashed to one root.
 * `crates/sequence/src/text/visible.rs` is the same, byte for byte.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar, TEXT } from "../digest";
import { ID, Id } from "../id";
import { Values } from "../values";

const LEAF = 256;

export class Run {
  constructor(
    readonly first: Id,
    public text: string,
  ) {}

  get len(): number {
    let count = 0;
    for (const _ of this.text) count++;
    return count;
  }

  split(at: number): Run {
    const chars = Array.from(this.text);
    const tail = new Run(this.first.add(at), chars.slice(at).join(""));
    this.text = chars.slice(0, at).join("");
    return tail;
  }

  joins(next: Run): boolean {
    return this.text.length > 0 && this.first.add(this.len - 1).precedes(next.first);
  }

  /** The leaf's bytes: `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)`. */
  get leaf(): Uint8Array {
    return new Grammar().byte(TEXT).id(this.first).u16(this.len).lp(Values.utf8(this.text)).bytes;
  }

  get digest(): Uint8Array {
    return Digest.leaf(this.leaf);
  }

  /** The level the leaf's key draws. */
  get level(): number {
    return Digest.level(this.first.bytes);
  }

  /** Cut a maximal run into leaves at clocks that are multiples of 256. */
  cut(out: Run[]): void {
    const chars = Array.from(this.text);
    let at = 0;
    while (at < chars.length) {
      const offset = this.first.clock + at;
      const take = Math.min(LEAF - (offset % LEAF), chars.length - at);
      out.push(new Run(this.first.add(at), chars.slice(at, at + take).join("")));
      at += take;
    }
  }
}

export class Runs {
  constructor(readonly runs: Run[] = []) {}

  /** Runs joined where id-consecutive and cut into leaves at offsets that are multiples of 256. */
  static leaves(runs: readonly Run[]): Run[] {
    const joined: Run[] = [];
    for (const run of runs) {
      if (run.text.length === 0) continue;
      const last = joined.at(-1);
      if (last?.joins(run)) last.text += run.text;
      else joined.push(new Run(run.first, run.text));
    }
    const out: Run[] = [];
    for (const run of joined) run.cut(out);
    return out;
  }

  get len(): number {
    return this.runs.reduce((sum, run) => sum + run.len, 0);
  }

  get text(): string {
    return this.runs.map((run) => run.text).join("");
  }

  #at(rank: number): [number, number] | undefined {
    let left = rank;
    for (let index = 0; index < this.runs.length; index++) {
      const len = this.runs[index]?.len ?? 0;
      if (left < len) return [index, left];
      left -= len;
    }
    return undefined;
  }

  id(rank: number): Id | undefined {
    const at = this.#at(rank);
    return at === undefined ? undefined : this.runs[at[0]]?.first.add(at[1]);
  }

  #cut(rank: number): number {
    const at = this.#at(rank);
    if (at === undefined) return this.runs.length;
    const [index, offset] = at;
    const run = this.runs[index];
    if (offset === 0 || run === undefined) return index;
    this.runs.splice(index + 1, 0, run.split(offset));
    return index + 1;
  }

  insert(rank: number, first: Id, text: string): void {
    const index = this.#cut(rank);
    this.runs.splice(index, 0, new Run(first, text));
    this.#join(index);
  }

  delete(rank: number, len: number): Id | undefined {
    const first = this.id(rank);
    if (first === undefined) return undefined;
    const start = this.#cut(rank);
    const end = this.#cut(rank + len);
    this.runs.splice(start, end - start);
    if (start > 0) this.#join(start - 1);
    return first;
  }

  #join(at: number): void {
    let index = at;
    const before = this.runs[index - 1];
    const here = this.runs[index];
    if (before !== undefined && here !== undefined && before.joins(here)) {
      before.text += here.text;
      this.runs.splice(index, 1);
      index--;
    }
    const run = this.runs[index];
    const after = this.runs[index + 1];
    if (run !== undefined && after !== undefined && run.joins(after)) {
      run.text += after.text;
      this.runs.splice(index + 1, 1);
    }
  }

  encode(): Uint8Array {
    return Bytes.encode((out) => {
      out.count(this.runs.length);
      for (const run of this.runs) {
        out.raw(run.first.bytes);
        out.str(run.text);
      }
    });
  }

  static decode(bytes: Uint8Array): Runs {
    const reader = new Reader(bytes);
    const count = reader.count();
    const runs: Run[] = [];
    for (let at = 0; at < count; at++) {
      const first = Id.decode(reader.take(ID)) ?? reader.refuse("an id");
      runs.push(new Run(first, reader.str()));
    }
    reader.finish();
    return new Runs(runs);
  }
}
