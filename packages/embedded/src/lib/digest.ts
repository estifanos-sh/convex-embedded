import { Domain, Keyed } from "./domain";
import { Writer } from "./writer";
import type { Hashed } from "../../../../docs/spec/runtime/value.yaml";
import type { Hasher as Framed } from "../../../../docs/spec/sync/contracts.yaml";

const INITIAL = new Int32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);

const BLOCK = 64;

/** {@link Hashed} */
interface Scratch {
  readonly schedule: Int32Array;
  readonly framed: Uint8Array;
  text: Writer | undefined;
  /** {@link Hashed} */
  outer: Hasher | undefined;
}

/** {@link Framed} {@link Hashed} */
export class Hasher {
  readonly #words = INITIAL.slice();
  readonly #pending = new Uint8Array(BLOCK);
  /** {@link Hashed} */
  readonly #scratch: Scratch;
  #held = 0;
  #length = 0;
  /** {@link Hashed} */
  #outer: Hasher | undefined;

  constructor(
    domain: Domain,
    scratch: Scratch = {
      schedule: new Int32Array(64),
      framed: new Uint8Array(4),
      text: undefined,
      outer: undefined,
    },
  ) {
    this.#scratch = scratch;
    this.fixed(domain.bytes);
  }

  /** {@link Hashed} */
  static keyed(this: void, domain: Keyed, secret: Uint8Array): Hasher {
    const key = new Uint8Array(BLOCK);
    key.set(secret.length > BLOCK ? Hasher.#raw().fixed(secret).finish() : secret);
    const hasher = Hasher.#raw().fixed(key.map((byte) => byte ^ 0x36));
    hasher.#outer = Hasher.#raw(hasher.#scratch).fixed(key.map((byte) => byte ^ 0x5c));
    return hasher.fixed(domain.bytes);
  }

  /** {@link Hashed} */
  copy(into?: Hasher): Hasher {
    const out = into ?? Hasher.#raw(this.#scratch);
    out.#words.set(this.#words);
    out.#pending.set(this.#pending);
    out.#held = this.#held;
    out.#length = this.#length;
    out.#outer = this.#outer;
    return out;
  }

  /** {@link Hashed} */
  reset(domain: Domain): this {
    this.#words.set(INITIAL);
    this.#held = 0;
    this.#length = 0;
    this.#outer = undefined;
    return this.fixed(domain.bytes);
  }

  /** {@link Framed} */
  bytes(part: Uint8Array): this {
    const framed = this.#scratch.framed;
    framed[0] = part.length >>> 24;
    framed[1] = (part.length >>> 16) & 0xff;
    framed[2] = (part.length >>> 8) & 0xff;
    framed[3] = part.length & 0xff;
    return this.fixed(framed).fixed(part);
  }

  /** {@link Framed} */
  text(part: string): this {
    const text = (this.#scratch.text ??= new Writer());
    text.clear();
    text.utf8(part);
    return this.bytes(text.finish());
  }

  /** {@link Framed} */
  fixed(part: Uint8Array): this {
    const length = part.length;
    let at = 0;
    this.#length += length;
    const pending = this.#pending;
    if (this.#held > 0) {
      at = Math.min(BLOCK - this.#held, length);
      // docs/spec/runtime/value.yaml, Hashed
      for (let index = 0; index < at; index++) pending[this.#held + index] = part[index] ?? 0;
      this.#held += at;
      if (this.#held < BLOCK) return this;
      this.#block(pending, 0);
      this.#held = 0;
    }
    for (; length - at >= BLOCK; at += BLOCK) this.#block(part, at);
    if (at === 0) pending.set(part);
    else for (let index = at; index < length; index++) pending[index - at] = part[index] ?? 0;
    this.#held = length - at;
    return this;
  }

  finish(into?: Uint8Array): Uint8Array {
    const bitLength = this.#length * 8;
    const pending = this.#pending;
    pending[this.#held] = 0x80;
    pending.fill(0, this.#held + 1);
    if (this.#held + 9 > BLOCK) {
      this.#block(pending, 0);
      pending.fill(0);
    }
    Hasher.#word(pending, BLOCK - 8, Math.floor(bitLength / 0x1_0000_0000));
    Hasher.#word(pending, BLOCK - 4, bitLength >>> 0);
    this.#block(pending, 0);
    this.#held = 0;
    if (this.#outer === undefined) return this.#digest(into);
    const outer = this.#outer.copy(this.#scratch.outer);
    this.#scratch.outer = outer;
    return outer.fixed(this.#digest()).finish(into);
  }

  static #word(this: void, into: Uint8Array, at: number, word: number): void {
    into[at] = word >>> 24;
    into[at + 1] = (word >>> 16) & 0xff;
    into[at + 2] = (word >>> 8) & 0xff;
    into[at + 3] = word & 0xff;
  }

  /** {@link Framed} */
  static #raw(scratch?: Scratch): Hasher {
    return new Hasher(Domain.FILE, scratch);
  }

  #digest(out: Uint8Array = new Uint8Array(32)): Uint8Array {
    const words = this.#words;
    for (let index = 0; index < 8; index += 1) Hasher.#word(out, index * 4, words[index] ?? 0);
    return out;
  }

  // docs/spec/runtime/value.yaml, Hashed
  #block(bytes: Uint8Array, offset: number): void {
    const schedule = this.#scratch.schedule;
    for (let index = 0, at = offset; index < 16; index += 1, at += 4)
      schedule[index] =
        ((bytes[at] ?? 0) << 24) |
        ((bytes[at + 1] ?? 0) << 16) |
        ((bytes[at + 2] ?? 0) << 8) |
        (bytes[at + 3] ?? 0);
    for (let index = 16; index < 64; index += 1) {
      const left = schedule[index - 15] ?? 0;
      const right = schedule[index - 2] ?? 0;
      const s0 = ((left >>> 7) | (left << 25)) ^ ((left >>> 18) | (left << 14)) ^ (left >>> 3);
      const s1 =
        ((right >>> 17) | (right << 15)) ^ ((right >>> 19) | (right << 13)) ^ (right >>> 10);
      schedule[index] = ((schedule[index - 16] ?? 0) + s0 + (schedule[index - 7] ?? 0) + s1) | 0;
    }
    const words = this.#words;
    let a = words[0] ?? 0;
    let b = words[1] ?? 0;
    let c = words[2] ?? 0;
    let d = words[3] ?? 0;
    let e = words[4] ?? 0;
    let f = words[5] ?? 0;
    let g = words[6] ?? 0;
    let h = words[7] ?? 0;
    for (let index = 0; index < 64; index += 1) {
      const s1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const choose = (e & f) ^ (~e & g);
      const first = (h + s1 + choose + (ROUND[index] ?? 0) + (schedule[index] ?? 0)) | 0;
      const s0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const majority = (a & b) ^ (a & c) ^ (b & c);
      const second = (s0 + majority) | 0;
      h = g;
      g = f;
      f = e;
      e = (d + first) | 0;
      d = c;
      c = b;
      b = a;
      a = (first + second) | 0;
    }
    words[0] += a;
    words[1] += b;
    words[2] += c;
    words[3] += d;
    words[4] += e;
    words[5] += f;
    words[6] += g;
    words[7] += h;
  }
}

export { Hex } from "./hex";

const ROUND = new Int32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);
