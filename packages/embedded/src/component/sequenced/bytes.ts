/** Convex hands bytes as an `ArrayBuffer`; the engine reads and writes `Uint8Array`. */
export class Bytes {
  static buffer(this: void, bytes: Uint8Array): ArrayBuffer {
    return bytes.slice().buffer;
  }

  static of(this: void, value: ArrayBuffer): Uint8Array {
    return new Uint8Array(value);
  }

  static equal(this: void, a: Uint8Array, b: Uint8Array): boolean {
    return a.length === b.length && a.every((byte, at) => byte === b[at]);
  }

  static hex(this: void, bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  }

  /** `u64be(value)`, as the protocol's grammars frame a seq or a counter. */
  static u64(this: void, value: number | bigint): Uint8Array {
    const out = new Uint8Array(8);
    new DataView(out.buffer).setBigUint64(0, BigInt(value));
    return out;
  }
}
