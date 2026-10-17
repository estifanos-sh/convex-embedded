import { Hex } from "./digest";

/**
 * A document id the device mints, `<table>|<32 lowercase hex>` (`Minted` in `crates/value`): a
 * table name that is not empty and holds no `|`, then the sixteen bytes its digits spell, the
 * first digit the high nibble of the first byte. The value encoding writes every string of this
 * shape as `Tag.ID`, its table as text and then its sixteen bytes, and no other way.
 */
export class Minted {
  /** The UTF-16 units, and UTF-8 bytes, after the table: its `|` and 32 digits. */
  static readonly SUFFIX = 33;

  /**
   * Where the table of the id `text` spells ends, or -1 for text of any other shape. Only text
   * whose last 33 units are a `|` and lowercase hex digits is read further than two units.
   */
  static split(this: void, text: string): number {
    const length = text.length;
    const split = length - Minted.SUFFIX;
    if (split <= 0 || text.charCodeAt(split) !== 0x7c) return -1;
    for (let index = split + 1; index < length; index++) {
      const code = text.charCodeAt(index);
      if (code < 0x30 || (code > 0x39 && code < 0x61) || code > 0x66) return -1;
    }
    return text.indexOf("|") === split ? split : -1;
  }

  /** Writes the sixteen bytes the digits of `text` past `split` spell into `out` at `at`. */
  static pack(this: void, text: string, split: number, out: Uint8Array, at: number): void {
    for (let index = 0; index < 16; index++) {
      const from = split + 1 + index * 2;
      out[at + index] = (Minted.nibble(text, from) << 4) | Minted.nibble(text, from + 1);
    }
  }

  /** The text of the id of `table` whose sixteen bytes are `bits`. */
  static text(this: void, table: string, bits: Uint8Array): string {
    return `${table}|${Hex.encode(bits)}`;
  }

  /** Whether `table` can be a minted id's: not empty, and holding no `|`. */
  static table(this: void, table: string): boolean {
    return table.length > 0 && !table.includes("|");
  }

  private static nibble(this: void, text: string, at: number): number {
    const code = text.charCodeAt(at);
    return code <= 0x39 ? code - 0x30 : code - 0x57;
  }
}
