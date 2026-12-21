/** {@link Ranked} */
import type { Reader } from "../../lib/reader";
import type { Writer } from "../../lib/writer";
import { type Author, type Era, Rank } from "./rank";
import type { Ranked } from "../../../../../docs/spec/sync/peers.yaml";

export class Reference {
  constructor(
    readonly author: Author,
    readonly turn: number,
    readonly digest: Uint8Array,
    readonly era: Era,
    readonly depth: bigint,
  ) {}

  static decode(this: void, input: Reader): Reference {
    const word = (): number => {
      const bytes = input.take(4);
      return (bytes[0] | (bytes[1] << 8) | (bytes[2] << 16) | (bytes[3] << 24)) >>> 0;
    };
    const author = { account: word(), device: word() };
    const turn = word();
    const digest = input.take(32).slice();
    const era = { successions: word(), removals: word() };
    const low = word();
    const depth = (BigInt(word()) << 32n) | BigInt(low);
    return new Reference(author, turn, digest, era, depth);
  }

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
