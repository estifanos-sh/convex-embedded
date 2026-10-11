/**
 * The visible identity-bearing state of a text field and its digest's primitives (protocol §2.5).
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
}

/** The digest's primitives (§2.5), which the paged tree (`pages.ts`) composes. */
export class Digest {
  /** A leaf's digest: `H(leaf, 0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8))`. */
  static leaf(run: Run): Uint8Array {
    const utf8 = encoder.encode(run.text);
    const leaf = new Uint8Array(1 + 29 + 2 + 4 + utf8.length);
    leaf[0] = TEXT;
    leaf.set(run.first.bytes, 1);
    new DataView(leaf.buffer).setUint16(30, run.len);
    leaf.set(Hash.lp(utf8), 32);
    return Hash.of("leaf", leaf);
  }

  /** `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes. */
  static level(key: Uint8Array): number {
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

  /** `H(page, u8(level) ‖ u32be(count) ‖ child digests)`. */
  static page(level: number, digests: readonly Uint8Array[]): Uint8Array {
    const bytes = new Uint8Array(5 + digests.length * 32);
    bytes[0] = level;
    new DataView(bytes.buffer).setUint32(1, digests.length);
    digests.forEach((digest, at) => bytes.set(digest, 5 + at * 32));
    return Hash.of("page", bytes);
  }

  /** `H(root, 0x01 ‖ tree)`, `tree = H(tree, u8(top) ‖ digest(top))`, or `H(tree, 0xFF)` empty. */
  static root(top: { readonly id: Uint8Array; readonly level: number } | undefined): Uint8Array {
    const tree =
      top === undefined
        ? Hash.of("tree", new Uint8Array([0xff]))
        : Hash.of("tree", new Uint8Array([top.level]), top.id);
    return Hash.of("root", new Uint8Array([TEXT]), tree);
  }

  /** Cut a maximal run into leaves at offsets that are multiples of 256. */
  static cut(run: Run, out: Run[]): void {
    const chars = Array.from(run.text);
    let at = 0;
    while (at < chars.length) {
      const offset = run.first.offset + at;
      const take = Math.min(LEAF - (offset % LEAF), chars.length - at);
      out.push(new Run(run.first.add(at), chars.slice(at, at + take).join("")));
      at += take;
    }
  }
}
