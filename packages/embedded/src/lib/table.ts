const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";

/**
 * A deployment table number and the hosted ids it spells (convex-backend `crates/value/src/id_v6.rs`):
 * base32 text of the number's varint, sixteen bytes and their Fletcher-16 checksum, in one
 * canonical spelling.
 */
export class TableNumber {
  /** The shortest hosted id, a table numbered below 128. */
  static readonly SHORTEST_ID = 31;
  /** The longest hosted id, a table numbered past 2^28. */
  static readonly LONGEST_ID = 37;

  /** The table number `id` carries, or `undefined` when the text is no hosted id. */
  static decode(id: string): number | undefined {
    if (id.length < 31 || id.length > 37) return undefined;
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
    let table = 0;
    let at = 0;
    for (;;) {
      const byte = bytes[at];
      if (byte === undefined || at >= 5) return undefined;
      table += (byte & 0x7f) * 2 ** (7 * at);
      at += 1;
      if (byte < 0x80) break;
    }
    if (table === 0 || table > 0xffffffff || (at > 1 && bytes[at - 1] === 0)) return undefined;
    if (bytes.length !== at + 18) return undefined;
    const [low, high] = TableNumber.checksum(bytes.slice(0, at + 16));
    return bytes[at + 16] === low && bytes[at + 17] === high ? table : undefined;
  }

  /** The length of every hosted id of table `number`; the store's `hosted_id_length` agrees. */
  static length(number: number): number {
    return Math.ceil(((TableNumber.varint(number).length + 18) * 8) / 5);
  }

  private static varint(number: number): number[] {
    const bytes: number[] = [];
    let rest = number;
    while (rest >= 0x80) {
      bytes.push((rest % 0x80) | 0x80);
      rest = Math.floor(rest / 0x80);
    }
    bytes.push(rest);
    return bytes;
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
