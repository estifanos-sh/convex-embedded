import { Hasher } from "./digest";
import { Domain } from "./domain";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";

const encoder = new TextEncoder();

/**
 * {@link Answered}: SipHash-1-3 (Aumasson and Bernstein, "SipHash: a fast short-input PRF", 2012;
 * one compression round a word, three to finish, as Rust's own `HashMap` keys it) under the key
 * the first sixteen bytes of the `remote/record-print-key` digest of a record's seed's UTF-8, as
 * `Sip` in `crates/value` computes it. Each 64-bit word is held as two int32 halves, high and low,
 * which V8 keeps unboxed; a word is read little-endian through one view of the bytes.
 */
export class Sip {
  readonly #key = new Int32Array(4);
  readonly #out = new Uint8Array(8);

  constructor(seed: string) {
    const digest = new Hasher(Domain.PRINT_KEY).fixed(encoder.encode(seed)).finish();
    for (let word = 0; word < 4; word += 1) this.#key[word] = Sip.#word(digest, word * 4);
  }

  /** The hash of `bytes`, its eight bytes little-endian, valid until this key's next hash. */
  hash(bytes: Uint8Array): Uint8Array {
    const key = this.#key;
    const k0l = key[0] ?? 0;
    const k0h = key[1] ?? 0;
    const k1l = key[2] ?? 0;
    const k1h = key[3] ?? 0;
    let v0h = k0h ^ 0x736f6d65;
    let v0l = k0l ^ 0x70736575;
    let v1h = k1h ^ 0x646f7261;
    let v1l = k1l ^ 0x6e646f6d;
    let v2h = k0h ^ 0x6c796765;
    let v2l = k0l ^ 0x6e657261;
    let v3h = k1h ^ 0x74656462;
    let v3l = k1l ^ 0x79746573;
    const length = bytes.length;
    const view = new DataView(bytes.buffer, bytes.byteOffset, length);
    const words = (length >>> 3) + 1;
    for (let step = 0; step < words + 3; step += 1) {
      let ml = 0;
      let mh = 0;
      if (step < words - 1) {
        ml = view.getInt32(step * 8, true);
        mh = view.getInt32(step * 8 + 4, true);
      } else if (step === words - 1) {
        const at = step * 8;
        for (let index = length - 1; index >= at; index -= 1) {
          const byte = bytes[index] ?? 0;
          if (index - at < 4) ml |= byte << ((index - at) * 8);
          else mh |= byte << ((index - at - 4) * 8);
        }
        mh |= (length & 0xff) << 24;
      } else if (step === words) v2l ^= 0xff;
      v3h ^= mh;
      v3l ^= ml;
      let low = (v0l + v1l) | 0;
      v0h = (v0h + v1h + (low >>> 0 < v0l >>> 0 ? 1 : 0)) | 0;
      v0l = low;
      let high = v1h;
      v1h = (v1h << 13) | (v1l >>> 19);
      v1l = (v1l << 13) | (high >>> 19);
      v1h ^= v0h;
      v1l ^= v0l;
      high = v0h;
      v0h = v0l;
      v0l = high;
      low = (v2l + v3l) | 0;
      v2h = (v2h + v3h + (low >>> 0 < v2l >>> 0 ? 1 : 0)) | 0;
      v2l = low;
      high = v3h;
      v3h = (v3h << 16) | (v3l >>> 16);
      v3l = (v3l << 16) | (high >>> 16);
      v3h ^= v2h;
      v3l ^= v2l;
      low = (v0l + v3l) | 0;
      v0h = (v0h + v3h + (low >>> 0 < v0l >>> 0 ? 1 : 0)) | 0;
      v0l = low;
      high = v3h;
      v3h = (v3h << 21) | (v3l >>> 11);
      v3l = (v3l << 21) | (high >>> 11);
      v3h ^= v0h;
      v3l ^= v0l;
      low = (v2l + v1l) | 0;
      v2h = (v2h + v1h + (low >>> 0 < v2l >>> 0 ? 1 : 0)) | 0;
      v2l = low;
      high = v1h;
      v1h = (v1h << 17) | (v1l >>> 15);
      v1l = (v1l << 17) | (high >>> 15);
      v1h ^= v2h;
      v1l ^= v2l;
      high = v2h;
      v2h = v2l;
      v2l = high;
      v0h ^= mh;
      v0l ^= ml;
    }
    const out = this.#out;
    const low = v0l ^ v1l ^ v2l ^ v3l;
    const high = v0h ^ v1h ^ v2h ^ v3h;
    for (let index = 0; index < 4; index += 1) {
      out[index] = low >>> (index * 8);
      out[index + 4] = high >>> (index * 8);
    }
    return out;
  }

  /** The little-endian 32-bit word of `bytes` at `at`. */
  static #word(this: void, bytes: Uint8Array, at: number): number {
    return (
      (bytes[at] ?? 0) |
      ((bytes[at + 1] ?? 0) << 8) |
      ((bytes[at + 2] ?? 0) << 16) |
      ((bytes[at + 3] ?? 0) << 24)
    );
  }
}
