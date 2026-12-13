import { Hex } from "./hex";
import type { Minted as Mint } from "../../../../docs/spec/storage/ids.md";
import type { Encoded } from "../../../../docs/spec/runtime/value.yaml";

/** {@link Mint} {@link Encoded} */
export class Minted {
  /** {@link Mint} */
  static readonly SUFFIX = 37;

  private constructor(
    readonly id: string,
    readonly splitAt: number,
  ) {}

  /** {@link Mint} */
  get table(): string {
    return this.id.slice(0, this.splitAt);
  }

  /** {@link Mint} */
  pack(out: Uint8Array, at: number): void {
    Minted.pack(this.id, this.splitAt, out, at);
  }

  /** {@link Mint} */
  static decode(this: void, text: string): Minted | undefined {
    const split = Minted.split(text);
    return split < 0 ? undefined : new Minted(text, split);
  }

  /** {@link Mint} */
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

  /** {@link Mint} */
  private static digits(this: void, text: string, at: number): number {
    const high = Minted.digit(text.charCodeAt(at));
    const low = Minted.digit(text.charCodeAt(at + 1));
    return high < 0 || low < 0 ? -1 : (high << 4) | low;
  }

  private static digit(this: void, code: number): number {
    if (code >= 0x30 && code <= 0x39) return code - 0x30;
    return code >= 0x61 && code <= 0x66 ? code - 0x57 : -1;
  }

  /** {@link Mint} */
  static pack(this: void, text: string, split: number, out: Uint8Array, at: number): void {
    for (let index = 0; index < 16; index++)
      out[at + index] = Minted.byte(text, split + 1 + index * 2);
  }

  /** {@link Mint} */
  static text(this: void, table: string, bits: Uint8Array): string {
    const check = Minted.check(table, table.length, bits);
    return `${table}|${Hex.encode(bits)}${Hex.encode(Uint8Array.of(check & 0xff, check >>> 8))}`;
  }

  /** {@link Mint} */
  static owner(this: void, text: string): string | undefined {
    const split = Minted.split(text);
    return split < 0 ? undefined : text.slice(0, split);
  }

  /** {@link Mint} */
  static table(this: void, table: string): boolean {
    return table.length > 0 && !table.includes("|");
  }

  /** {@link Mint} */
  private static check(this: void, text: string, end: number, bits: Uint8Array): number {
    let check = Minted.sum(text, end);
    for (const byte of bits) check = Minted.add(check, byte);
    return check;
  }

  /** {@link Mint} */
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

  /** {@link Mint} */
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
