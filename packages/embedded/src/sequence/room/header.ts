/**
 * What a room frame's header states of its order (docs/spec/sync/peers.yaml, Ranked, Checked): its
 * author and turn, its anchor and the audience log's chain digest there, its era, its body's
 * digest, its principal record (its writer and counter), the room chain before it (Forked), the
 * membership deletes it carries by digest, and its references; `digest` is the signed header's
 * own. `crates/sequence/src/room.rs`
 * is the same rule in Rust.
 */
import { Reader } from "../../lib/reader";
import { Writer } from "../../lib/writer";
import { type Author, type Era, Rank } from "./rank";
import { Reference } from "./reference";

/** An honest end names no frame of its own era at or past this depth (`honest_bounded`). */
export const BOUND = 1n << 62n;

/** The greatest depth a 64-bit reference carries; a depth saturates here as the Rust port's does. */
const MAXIMUM = (1n << 64n) - 1n;

/** The references a header may carry, `prev` and `top`. */
const REFERENCES = 2;

/** A writer's bytes (`id.ts`, `WRITER`). */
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
    readonly counter: bigint,
    readonly chain: Uint8Array,
    readonly deletes: readonly Uint8Array[],
    readonly references: readonly Reference[],
    readonly digest: Uint8Array,
  ) {}

  /** The header `encode` wrote, under the signed header's `digest`. */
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
    const counter = new DataView(input.take(8).slice().buffer).getBigUint64(0, true);
    const chain = input.take(32).slice();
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
      counter,
      chain,
      deletes,
      references,
      digest,
    );
  }

  /** One past the greatest depth its references carry in its own era, one of an earlier era
   * counting 0 (`depth_frame_only`). */
  get depth(): bigint {
    let deepest = 0n;
    for (const reference of this.references)
      if (Rank.eras(reference.era, this.era) === 0 && reference.depth > deepest)
        deepest = reference.depth;
    return deepest < MAXIMUM ? deepest + 1n : MAXIMUM;
  }

  /** A header that refutes itself: a depth past the bound, more than two references, a reference to
   * its own author other than the previous turn's, or one of a later era than its own
   * (`malformed_convicts`). */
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

  /** The header's order fields and principal record as they travel and are signed. */
  encode(): Uint8Array {
    const fixed = new Uint8Array(88 + WRITER + 8 + 32);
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
    view.setBigUint64(88 + WRITER, this.counter, true);
    fixed.set(this.chain.subarray(0, 32), 88 + WRITER + 8);
    const out = new Writer(
      fixed.length + 2 + 32 * this.deletes.length + 60 * this.references.length,
    );
    out.raw(fixed);
    out.count(this.deletes.length);
    for (const deleted of this.deletes) out.raw(deleted);
    out.count(this.references.length);
    for (const reference of this.references) reference.encode(out);
    return out.finish();
  }
}
