import { Hex } from "./digest";

const encoder = new TextEncoder();

/**
 * A document id the device mints, `<table>|<36 lowercase hex>` (`Minted` in `crates/value`): a
 * table name that is not empty and holds no `|`, then the sixteen bytes its first 32 digits spell,
 * the first digit the high nibble of the first byte, then two check bytes, a Fletcher-16 of the
 * table's UTF-8 and the sixteen bytes, so text no device minted, or one minted for another table,
 * is never read as one. The value encoding writes every string of this shape as `Tag.ID`, its
 * table as text and then its sixteen bytes, and no other way.
 */
export class Minted {
  /** The UTF-16 units, and UTF-8 bytes, after the table: its `|` and 36 digits. */
  static readonly SUFFIX = 37;

  /**
   * Where the table of the id `text` spells ends, or -1 for text of any other shape or whose check
   * fails. Only text whose last 37 units are a `|` and lowercase hex digits is read further than
   * two units.
   */
  static split(this: void, text: string): number {
    const length = text.length;
    const split = length - Minted.SUFFIX;
    if (split <= 0 || text.charCodeAt(split) !== 0x7c) return -1;
    for (let index = split + 1; index < length; index++) {
      const code = text.charCodeAt(index);
      if (code < 0x30 || (code > 0x39 && code < 0x61) || code > 0x66) return -1;
    }
    if (text.indexOf("|") !== split) return -1;
    const bits = new Uint8Array(16);
    Minted.pack(text, split, bits, 0);
    const check = Minted.check(text.slice(0, split), bits);
    return Minted.byte(text, split + 33) === (check & 0xff) &&
      Minted.byte(text, split + 35) === check >>> 8
      ? split
      : -1;
  }

  /** Writes the sixteen bytes the digits of `text` past `split` spell into `out` at `at`. */
  static pack(this: void, text: string, split: number, out: Uint8Array, at: number): void {
    for (let index = 0; index < 16; index++)
      out[at + index] = Minted.byte(text, split + 1 + index * 2);
  }

  /** The text of the id of `table` whose sixteen bytes are `bits`. */
  static text(this: void, table: string, bits: Uint8Array): string {
    const check = Minted.check(table, bits);
    return `${table}|${Hex.encode(bits)}${Hex.encode(Uint8Array.of(check & 0xff, check >>> 8))}`;
  }

  /** The table the id `text` spells was minted for, or `undefined` for text no device minted. */
  static owner(this: void, text: string): string | undefined {
    const split = Minted.split(text);
    return split < 0 ? undefined : text.slice(0, split);
  }

  /** Whether `table` can be a minted id's: not empty, and holding no `|`. */
  static table(this: void, table: string): boolean {
    return table.length > 0 && !table.includes("|");
  }

  /** Fletcher-16 of `table`'s UTF-8 then `bits`: the low sum in the low byte. */
  private static check(this: void, table: string, bits: Uint8Array): number {
    let low = 0;
    let high = 0;
    const add = (byte: number): void => {
      low = (low + byte) & 0xff;
      high = (high + low) & 0xff;
    };
    for (const byte of encoder.encode(table)) add(byte);
    for (const byte of bits) add(byte);
    return low | (high << 8);
  }

  private static byte(this: void, text: string, at: number): number {
    return (Minted.nibble(text, at) << 4) | Minted.nibble(text, at + 1);
  }

  private static nibble(this: void, text: string, at: number): number {
    const code = text.charCodeAt(at);
    return code <= 0x39 ? code - 0x30 : code - 0x57;
  }
}
