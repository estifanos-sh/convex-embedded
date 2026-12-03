import { Hex } from "./digest";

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
   * fails. Only text whose only `|` stands 37 units from its end is read further.
   */
  static split(this: void, text: string): number {
    const length = text.length;
    const split = length - Minted.SUFFIX;
    if (split <= 0 || text.charCodeAt(split) !== 0x7c || text.indexOf("|") !== split) return -1;
    let check = Minted.sum(text, split);
    for (let index = 0; index < 16; index++) {
      const byte = Minted.digits(text, split + 1 + index * 2);
      if (byte < 0) return -1;
      check = Minted.add(check, byte);
    }
    return Minted.digits(text, split + 33) === (check & 0xff) &&
      Minted.digits(text, split + 35) === check >>> 8
      ? split
      : -1;
  }

  /** The byte the two lowercase hex digits at `at` spell, or -1 where either is none. */
  private static digits(this: void, text: string, at: number): number {
    const high = Minted.digit(text.charCodeAt(at));
    const low = Minted.digit(text.charCodeAt(at + 1));
    return high < 0 || low < 0 ? -1 : (high << 4) | low;
  }

  private static digit(this: void, code: number): number {
    if (code >= 0x30 && code <= 0x39) return code - 0x30;
    return code >= 0x61 && code <= 0x66 ? code - 0x57 : -1;
  }

  /** Writes the sixteen bytes the digits of `text` past `split` spell into `out` at `at`. */
  static pack(this: void, text: string, split: number, out: Uint8Array, at: number): void {
    for (let index = 0; index < 16; index++)
      out[at + index] = Minted.byte(text, split + 1 + index * 2);
  }

  /** The text of the id of `table` whose sixteen bytes are `bits`. */
  static text(this: void, table: string, bits: Uint8Array): string {
    const check = Minted.check(table, table.length, bits);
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

  /**
   * Fletcher-16 of the UTF-8 of `text`'s first `end` units, its table, then `bits`: the low sum in
   * the low byte.
   */
  private static check(this: void, text: string, end: number, bits: Uint8Array): number {
    let check = Minted.sum(text, end);
    for (const byte of bits) check = Minted.add(check, byte);
    return check;
  }

  /**
   * Fletcher-16 of the UTF-8 of `text`'s first `end` units, summed as it is spelled, as
   * `TextEncoder` spells it (a lone surrogate as U+FFFD), so every id a replay checks costs no copy
   * of its table.
   */
  private static sum(this: void, text: string, end: number): number {
    let check = 0;
    for (let index = 0; index < end; index++) {
      let code = text.charCodeAt(index);
      if (code < 0x80) {
        check = Minted.add(check, code);
        continue;
      }
      if (code < 0x800) {
        check = Minted.add(check, 0xc0 | (code >>> 6));
        check = Minted.add(check, 0x80 | (code & 0x3f));
        continue;
      }
      if (code >= 0xd800 && code <= 0xdfff) {
        const next = index + 1 < end ? text.charCodeAt(index + 1) : 0;
        if (code <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) {
          code = 0x10000 + ((code - 0xd800) << 10) + (next - 0xdc00);
          index++;
          check = Minted.add(check, 0xf0 | (code >>> 18));
          check = Minted.add(check, 0x80 | ((code >>> 12) & 0x3f));
          check = Minted.add(check, 0x80 | ((code >>> 6) & 0x3f));
          check = Minted.add(check, 0x80 | (code & 0x3f));
          continue;
        }
        code = 0xfffd;
      }
      check = Minted.add(check, 0xe0 | (code >>> 12));
      check = Minted.add(check, 0x80 | ((code >>> 6) & 0x3f));
      check = Minted.add(check, 0x80 | (code & 0x3f));
    }
    return check;
  }

  /** `check`, its low sum in the low byte, with `byte` added. */
  private static add(this: void, check: number, byte: number): number {
    const low = ((check & 0xff) + byte) & 0xff;
    return low | ((((check >>> 8) + low) & 0xff) << 8);
  }

  private static byte(this: void, text: string, at: number): number {
    return (Minted.nibble(text, at) << 4) | Minted.nibble(text, at + 1);
  }

  private static nibble(this: void, text: string, at: number): number {
    const code = text.charCodeAt(at);
    return code <= 0x39 ? code - 0x30 : code - 0x57;
  }
}
