import type { Hashed } from "../../../../docs/spec/runtime/value.yaml";

const NIBBLES = "0123456789abcdef";

const DIGITS = Array.from({ length: 256 }, (_, byte) => byte.toString(16).padStart(2, "0"));

/** {@link Hashed} */
export class Hex {
  static encode(this: void, bytes: Uint8Array | ArrayBuffer): string {
    const view = bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : bytes;
    let out = "";
    for (let at = 0; at < view.length; at += 1) out += DIGITS[view[at] ?? 0] ?? "";
    return out;
  }

  /** {@link Hashed} */
  static decode(this: void, text: string): Uint8Array | undefined {
    if (text.length % 2 !== 0) return undefined;
    const out = new Uint8Array(text.length / 2);
    for (let at = 0; at < out.length; at++) {
      const high = NIBBLES.indexOf(text[at * 2] ?? "");
      const low = NIBBLES.indexOf(text[at * 2 + 1] ?? "");
      if (high < 0 || low < 0) return undefined;
      out[at] = high * 16 + low;
    }
    return out;
  }
}
