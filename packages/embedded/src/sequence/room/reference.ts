/**
 * A frame as another names it (docs/spec/sync/peers.yaml, Ranked): the named header's own author,
 * turn, digest, era and depth, 60 bytes. `crates/sequence/src/room.rs` is the same rule in Rust.
 */
import type { Reader } from "../../lib/reader";
import type { Writer } from "../../lib/writer";
import { type Author, type Era, Rank } from "./rank";

export class Reference {
  constructor(
    readonly author: Author,
    readonly turn: number,
    readonly digest: Uint8Array,
    readonly era: Era,
    readonly depth: bigint,
  ) {}

  /** The reference `encode` wrote. */
  static decode(this: void, input: Reader): Reference {
    const word = (): number => new DataView(input.take(4).slice().buffer).getUint32(0, true);
    const author = { account: word(), device: word() };
    const turn = word();
    const digest = input.take(32).slice();
    const era = { successions: word(), removals: word() };
    const depth = new DataView(input.take(8).slice().buffer).getBigUint64(0, true);
    return new Reference(author, turn, digest, era, depth);
  }

  /** The rank of this reference's write `op`, as a landed cell's source states it. */
  rank(op: number): Rank {
    return new Rank(this.era, this.depth, this.author, this.turn, op);
  }

  encode(out: Writer): void {
    const bytes = new Uint8Array(60);
    const view = new DataView(bytes.buffer);
    view.setUint32(0, this.author.account, true);
    view.setUint32(4, this.author.device, true);
    view.setUint32(8, this.turn, true);
    bytes.set(this.digest.subarray(0, 32), 12);
    view.setUint32(44, this.era.successions, true);
    view.setUint32(48, this.era.removals, true);
    view.setBigUint64(52, this.depth, true);
    out.raw(bytes);
  }
}
