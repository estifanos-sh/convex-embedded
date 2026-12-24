/** {@link Headed} */
import type { Reader } from "../../lib/reader";
import type { Writer } from "../../lib/writer";
import { type Author, type Era, Rank } from "./rank";
import type { Headed } from "../../../../../docs/spec/sync/peers.yaml";

export class Reference {
  constructor(
    readonly author: Author,
    readonly turn: number,
    readonly digest: Uint8Array,
    readonly era: Era,
    readonly depth: bigint,
  ) {}

  static decode(this: void, input: Reader): Reference {
    const bytes = input.take(60);
    const view = new DataView(bytes.buffer, bytes.byteOffset, 60);
    return new Reference(
      { account: view.getUint32(0, true), device: view.getUint32(4, true) },
      view.getUint32(8, true),
      bytes.slice(12, 44),
      { successions: view.getUint32(44, true), removals: view.getUint32(48, true) },
      view.getBigUint64(52, true),
    );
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
