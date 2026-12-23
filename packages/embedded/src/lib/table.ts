import { LIMITS } from "./limits";
import { Reader } from "./reader";
import { Writer } from "./writer";
import type { Spelled } from "../../../../docs/spec/storage/ids.md";

const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";
const DIGITS = Int8Array.from({ length: 128 }, (_, code) =>
  BASE32.indexOf(String.fromCharCode(code)),
);

/** {@link Spelled} */
export class TableNumber {
  constructor(readonly number: number) {}

  /** {@link Spelled} */
  get length(): number {
    return Math.ceil(((Writer.width(this.number) + 18) * 8) / 5);
  }

  /** {@link Spelled} */
  static decode(id: string): number | undefined {
    return TableNumber.parts(id)?.number;
  }

  /** {@link Spelled} */
  static parts(id: string): { number: number; internal: Uint8Array } | undefined {
    if (id.length < LIMITS.shortestId || id.length > LIMITS.longestId) return undefined;
    const bytes: number[] = [];
    let held = 0;
    let bits = 0;
    for (let at = 0; at < id.length; at++) {
      const digit = DIGITS[id.charCodeAt(at)] ?? -1;
      if (digit < 0) return undefined;
      held = ((held << 5) | digit) & 0xfff;
      bits += 5;
      if (bits >= 8) {
        bits -= 8;
        bytes.push((held >> bits) & 0xff);
      }
    }
    if (bits >= 5 || (held & ((1 << bits) - 1)) !== 0) return undefined;
    const reader = new Reader(Uint8Array.from(bytes));
    let table: number;
    try {
      table = reader.u32();
    } catch {
      return undefined;
    }
    const at = bytes.length - reader.rest.length;
    if (table === 0 || bytes.length !== at + 18) return undefined;
    const [low, high] = TableNumber.checksum(bytes.slice(0, at + 16));
    return bytes[at + 16] === low && bytes[at + 17] === high
      ? { number: table, internal: Uint8Array.from(bytes.slice(at, at + 16)) }
      : undefined;
  }

  /** {@link Spelled} */
  static encode(number: number, internal: Uint8Array): string {
    const bytes = [
      ...Writer.encode((out) => {
        out.u32(number);
        for (const byte of internal) out.byte(byte);
      }),
    ];
    bytes.push(...TableNumber.checksum(bytes));
    let text = "";
    let held = 0;
    let bits = 0;
    for (const byte of bytes) {
      held = ((held << 8) | byte) & 0xfff;
      bits += 8;
      while (bits >= 5) {
        bits -= 5;
        text += BASE32.charAt((held >> bits) & 31);
      }
    }
    return bits > 0 ? text + BASE32.charAt((held << (5 - bits)) & 31) : text;
  }

  private static checksum(bytes: readonly number[]): [number, number] {
    let low = 0;
    let high = 0;
    for (const byte of bytes) {
      low = (low + byte) & 0xff;
      high = (high + low) & 0xff;
    }
    return [low, high];
  }
}
