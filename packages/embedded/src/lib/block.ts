import type { Carried } from "../../../../docs/spec/fields/feeds.yaml";

/** LZ4's block format (lz4_Block_format.md) and its default table of 2^12 positions. */
const MATCH = 4;
const LAST = 5;
const LIMIT = 12;
const DISTANCE = 0xffff;
const BITS = 12;

/** One LZ4 block (`docs/engineering/size.yaml`, Blocks), as {@link Carried} sends them. */
export class Block {
  /** The most bytes a block of `size` bytes takes: LZ4's bound. */
  static bound(this: void, size: number): number {
    return size + Math.floor(size / 255) + 16;
  }

  static encode(this: void, raw: Uint8Array): Uint8Array {
    const out = new Uint8Array(Block.bound(raw.length));
    const table = new Int32Array(1 << BITS).fill(-1);
    const word = (at: number) =>
      (raw[at] ?? 0) |
      ((raw[at + 1] ?? 0) << 8) |
      ((raw[at + 2] ?? 0) << 16) |
      ((raw[at + 3] ?? 0) << 24);
    let written = 0;
    const length = (rest: number) => {
      for (; rest >= 255; rest -= 255) out[written++] = 255;
      out[written++] = rest;
    };
    const literals = (from: number, to: number, match: number) => {
      const count = to - from;
      out[written++] = (Math.min(count, 15) << 4) | Math.min(match, 15);
      if (count >= 15) length(count - 15);
      out.set(raw.subarray(from, to), written);
      written += count;
    };
    let anchor = 0;
    let at = 0;
    while (at < raw.length - LIMIT) {
      const spelled = word(at);
      const slot = Math.imul(spelled, 2654435761) >>> (32 - BITS);
      const from = table[slot] ?? -1;
      table[slot] = at;
      if (from < 0 || at - from > DISTANCE || word(from) !== spelled) {
        at += 1;
        continue;
      }
      let end = at + MATCH;
      while (end < raw.length - LAST && raw[end] === raw[from + end - at]) end += 1;
      const extra = end - at - MATCH;
      literals(anchor, at, extra);
      out[written++] = (at - from) & 0xff;
      out[written++] = (at - from) >>> 8;
      if (extra >= 15) length(extra - 15);
      at = end;
      anchor = end;
    }
    literals(anchor, raw.length, 0);
    return out.subarray(0, written);
  }
}
