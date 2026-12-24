/** {@link Headed} {@link Checked} */
import { Reader } from "../../lib/reader";
import { Writer } from "../../lib/writer";
import { Writer as Owner_ } from "../writer";
import { type Author, type Era, Rank } from "./rank";
import { Reference } from "./reference";
import type { Checked, Headed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Owner } from "../../../../../docs/spec/fields/ids.yaml";

export const BOUND = 1n << 62n;

const MAXIMUM = (1n << 64n) - 1n;

const REFERENCES = 2;

const WRITER = 17;

export class Header {
  constructor(
    readonly author: Author,
    readonly turn: number,
    readonly anchor: number,
    readonly log: Uint8Array,
    readonly era: Era,
    readonly body: Uint8Array,
    readonly writer: Uint8Array,
    readonly commit: Uint8Array,
    readonly counter: bigint,
    readonly chain: Uint8Array,
    readonly whole: boolean,
    readonly deletes: readonly Uint8Array[],
    readonly references: readonly Reference[],
    readonly digest: Uint8Array,
  ) {}

  static decode(this: void, bytes: Uint8Array, digest: Uint8Array): Header {
    const input = new Reader(bytes);
    const word = (): number => new DataView(input.take(4).slice().buffer).getUint32(0, true);
    const author = { account: word(), device: word() };
    const turn = word();
    const anchor = word();
    const log = input.take(32).slice();
    const era = { successions: word(), removals: word() };
    const body = input.take(32).slice();
    const writer = input.take(WRITER).slice();
    const commit = input.take(32).slice();
    const counter = new DataView(input.take(8).slice().buffer).getBigUint64(0, true);
    const chain = input.take(32).slice();
    const whole = input.bool();
    const deletes = Array.from({ length: input.count() }, () => input.take(32).slice());
    const references = Array.from({ length: input.count() }, () => Reference.decode(input));
    input.finish();
    return new Header(
      author,
      turn,
      anchor,
      log,
      era,
      body,
      writer,
      commit,
      counter,
      chain,
      whole,
      deletes,
      references,
      digest,
    );
  }

  get depth(): bigint {
    let deepest = 0n;
    for (const reference of this.references)
      if (Rank.eras(reference.era, this.era) === 0 && reference.depth > deepest)
        deepest = reference.depth;
    return deepest < MAXIMUM ? deepest + 1n : MAXIMUM;
  }

  /** {@link Owner} {@link Checked} */
  written(key: Uint8Array): boolean {
    if (this.counter === 0n && this.writer.every((byte) => byte === 0)) return true;
    const derived = Owner_.keyed(key, this.commit).bytes;
    return derived.every((byte, at) => byte === this.writer[at]);
  }

  get malformed(): boolean {
    return (
      BOUND < this.depth ||
      this.references.length > REFERENCES ||
      this.references.some(
        (reference) =>
          (Rank.authors(reference.author, this.author) === 0 && reference.turn + 1 !== this.turn) ||
          Rank.eras(this.era, reference.era) < 0,
      )
    );
  }

  rank(op: number): Rank {
    return new Rank(this.era, this.depth, this.author, this.turn, op);
  }

  encode(): Uint8Array {
    const fixed = new Uint8Array(88 + WRITER + 32 + 8 + 32);
    const view = new DataView(fixed.buffer);
    view.setUint32(0, this.author.account, true);
    view.setUint32(4, this.author.device, true);
    view.setUint32(8, this.turn, true);
    view.setUint32(12, this.anchor, true);
    fixed.set(this.log.subarray(0, 32), 16);
    view.setUint32(48, this.era.successions, true);
    view.setUint32(52, this.era.removals, true);
    fixed.set(this.body.subarray(0, 32), 56);
    fixed.set(this.writer.subarray(0, WRITER), 88);
    fixed.set(this.commit.subarray(0, 32), 88 + WRITER);
    view.setBigUint64(88 + WRITER + 32, this.counter, true);
    fixed.set(this.chain.subarray(0, 32), 88 + WRITER + 32 + 8);
    const out = new Writer(
      fixed.length + 3 + 32 * this.deletes.length + 60 * this.references.length,
    );
    out.raw(fixed);
    out.bool(this.whole);
    out.count(this.deletes.length);
    for (const deleted of this.deletes) out.raw(deleted);
    out.count(this.references.length);
    for (const reference of this.references) reference.encode(out);
    return out.finish();
  }
}
