/**
 * The visible identity-bearing state of a text field and its digest (protocol §2.5).
 * `crates/proto/src/visible.rs` is the same, byte for byte.
 */
import { Bytes, Read } from "./codec";
import { Hash, Scalar } from "./id";

const LEAF = 256;
const LEVEL_CAP = 51;
const TEXT = 0x01;
const encoder = new TextEncoder();

export class Run {
  constructor(
    readonly first: Scalar,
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
}

export class Runs {
  constructor(readonly runs: Run[] = []) {}

  get len(): number {
    return this.runs.reduce((sum, run) => sum + run.len, 0);
  }

  get text(): string {
    return this.runs.map((run) => run.text).join("");
  }

  #at(rank: number): [number, number] | undefined {
    let left = rank;
    for (let index = 0; index < this.runs.length; index++) {
      const len = (this.runs[index] as Run).len;
      if (left < len) return [index, left];
      left -= len;
    }
    return undefined;
  }

  id(rank: number): Scalar | undefined {
    const at = this.#at(rank);
    return at === undefined ? undefined : (this.runs[at[0]] as Run).first.add(at[1]);
  }

  #cut(rank: number): number {
    const at = this.#at(rank);
    if (at === undefined) return this.runs.length;
    const [index, offset] = at;
    if (offset === 0) return index;
    this.runs.splice(index + 1, 0, (this.runs[index] as Run).split(offset));
    return index + 1;
  }

  insert(rank: number, first: Scalar, text: string): void {
    const index = this.#cut(rank);
    this.runs.splice(index, 0, new Run(first, text));
    this.#join(index);
  }

  delete(rank: number, len: number): Scalar | undefined {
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
    if (before !== undefined && before.joins(this.runs[index] as Run)) {
      before.text += (this.runs[index] as Run).text;
      this.runs.splice(index, 1);
      index--;
    }
    const run = this.runs[index] as Run;
    const after = this.runs[index + 1];
    if (after !== undefined && run.joins(after)) {
      run.text += after.text;
      this.runs.splice(index + 1, 1);
    }
  }

  encode(): Uint8Array {
    const out = new Bytes();
    out.u64(this.runs.length);
    for (const run of this.runs) {
      out.bytes(run.first.bytes);
      out.str(run.text);
    }
    return out.finish();
  }

  static decode(bytes: Uint8Array): Runs {
    const read = new Read(bytes);
    const count = read.u64();
    const runs: Run[] = [];
    for (let at = 0; at < count; at++) {
      const first = Scalar.decode(read.bytes()) ?? read.refuse("a scalar id");
      runs.push(new Run(first, read.str()));
    }
    read.finish();
    return new Runs(runs);
  }

  get root(): Uint8Array {
    const digest = new Digest();
    digest.feed(this.runs);
    return digest.finish();
  }
}

type Child = readonly [key: Uint8Array, digest: Uint8Array];

export class Digest {
  #pending: Run | undefined;
  readonly #levels: { open: Child[]; closed: number }[] = [];

  feed(runs: readonly Run[]): void {
    for (const run of runs) {
      const pending = this.#pending;
      if (pending !== undefined && pending.joins(run)) pending.text += run.text;
      else {
        this.#pending = new Run(run.first, run.text);
        if (pending !== undefined) this.#leaves(pending);
      }
    }
  }

  #leaves(run: Run): void {
    const chars = Array.from(run.text);
    let at = 0;
    while (at < chars.length) {
      const offset = run.first.offset + at;
      const take = Math.min(LEAF - (offset % LEAF), chars.length - at);
      const first = run.first.add(at);
      const utf8 = encoder.encode(chars.slice(at, at + take).join(""));
      const leaf = new Uint8Array(1 + 29 + 2 + 4 + utf8.length);
      leaf[0] = TEXT;
      leaf.set(first.bytes, 1);
      new DataView(leaf.buffer).setUint16(30, take);
      leaf.set(Hash.lp(utf8), 32);
      this.#push(0, first.bytes, Hash.of("leaf", leaf));
      at += take;
    }
  }

  static #level(key: Uint8Array): number {
    let zeros = 0;
    for (const byte of Hash.of("level", key)) {
      if (byte === 0) zeros += 8;
      else {
        zeros += Math.clz32(byte) - 24;
        break;
      }
    }
    return Math.min(Math.floor(zeros / 5), LEVEL_CAP);
  }

  #push(level: number, key: Uint8Array, digest: Uint8Array): void {
    while (this.#levels.length <= level) this.#levels.push({ open: [], closed: 0 });
    (this.#levels[level] as { open: Child[] }).open.push([key, digest]);
    if (Digest.#level(key) > level) this.#close(level);
  }

  static #page(level: number, children: readonly Child[]): Uint8Array {
    const bytes = new Uint8Array(5 + children.length * 32);
    bytes[0] = level;
    new DataView(bytes.buffer).setUint32(1, children.length);
    children.forEach(([, digest], at) => bytes.set(digest, 5 + at * 32));
    return Hash.of("page", bytes);
  }

  #close(level: number): void {
    const held = this.#levels[level] as { open: Child[]; closed: number };
    const children = held.open;
    held.open = [];
    held.closed++;
    const last = children.at(-1);
    if (last !== undefined) this.#push(level + 1, last[0], Digest.#page(level, children));
  }

  finish(): Uint8Array {
    const pending = this.#pending;
    this.#pending = undefined;
    if (pending !== undefined) this.#leaves(pending);
    let tree: Uint8Array;
    for (let level = 0; ; level++) {
      const held = this.#levels[level];
      if (held === undefined) {
        tree = Hash.of("tree", new Uint8Array([0xff]));
        break;
      }
      if (held.closed === 0) {
        tree = Hash.of("tree", new Uint8Array([level]), Digest.#page(level, held.open));
        break;
      }
      if (held.open.length > 0) this.#close(level);
    }
    return Hash.of("root", new Uint8Array([TEXT]), tree);
  }
}
