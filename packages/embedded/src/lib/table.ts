import { LIMITS } from "./limits";
import { Reader } from "./reader";
import { Writer } from "./writer";

const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";

/**
 * A deployment table number and the hosted ids it spells (convex-backend `crates/value/src/id_v6.rs`):
 * base32 text of the number's varint, sixteen bytes and their Fletcher-16 checksum, in one
 * canonical spelling.
 */
export class TableNumber {
  constructor(readonly number: number) {}

  /** The length of every hosted id of the table; the store's `hosted_length` agrees. */
  get length(): number {
    return Math.ceil(((Writer.width(this.number) + 18) * 8) / 5);
  }

  /** The table number `id` carries, or `undefined` when the text is no hosted id. */
  static decode(id: string): number | undefined {
    if (id.length < LIMITS.shortestId || id.length > LIMITS.longestId) return undefined;
    const bytes: number[] = [];
    let held = 0;
    let bits = 0;
    for (const char of id) {
      const digit = BASE32.indexOf(char);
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
    return bytes[at + 16] === low && bytes[at + 17] === high ? table : undefined;
  }

  /** The hosted id of table `number` spelling `internal`, sixteen bytes. */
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
