import { Domain, type Keyed } from "./domain";
import { EmbeddedInvariantError } from "./error";

const INITIAL = new Int32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);

const BLOCK = 64;

/**
 * The one hash: every digest is `H(domain, framed parts)` under a domain the generated registry
 * names (`src/lib/domain.ts`, from `src/contract/digest.ts`), as `crates/value` `Hasher` derives it,
 * byte for byte. SHA-256 in plain synchronous JavaScript, so every host and every caller hashes
 * the same way, and the state between whole blocks can be kept and resumed.
 */
export class Hasher {
  readonly #words = INITIAL.slice();
  readonly #schedule = new Int32Array(64);
  readonly #pending = new Uint8Array(BLOCK);
  #view: DataView | undefined;
  #held = 0;
  #length = 0;
  /** A keyed hash's outer hash, its key's outer pad absorbed. */
  #outer: Hasher | undefined;

  constructor(domain: Domain) {
    this.fixed(domain.bytes);
  }

  /** HMAC-SHA256 under `secret` (RFC 2104), its message the domain and the parts. */
  static keyed(this: void, domain: Keyed, secret: Uint8Array): Hasher {
    const key = new Uint8Array(BLOCK);
    key.set(secret.length > BLOCK ? Hasher.#raw().fixed(secret).finish() : secret);
    const hasher = Hasher.#raw().fixed(key.map((byte) => byte ^ 0x36));
    hasher.#outer = Hasher.#raw().fixed(key.map((byte) => byte ^ 0x5c));
    return hasher.fixed(domain.bytes);
  }

  /**
   * A hash standing where this one stands, absorbing on its own: a keyed hash's pads and domain,
   * absorbed once, serve every message under its key.
   */
  copy(): Hasher {
    const out = Hasher.#raw();
    out.#words.set(this.#words);
    out.#pending.set(this.#pending);
    out.#held = this.#held;
    out.#length = this.#length;
    out.#outer = this.#outer;
    return out;
  }

  /** A hash under `domain` that absorbed `length` bytes of whole blocks and stood at `state`. */
  static resume(this: void, domain: Domain, state: Uint8Array, length: number): Hasher {
    if (state.length !== 32 || length % BLOCK !== 0 || length < domain.bytes.length)
      throw new EmbeddedInvariantError("a hash resumes from a whole-block state only.");
    const hasher = Hasher.#raw();
    const view = new DataView(state.buffer, state.byteOffset, 32);
    for (let index = 0; index < 8; index += 1) hasher.#words[index] = view.getInt32(index * 4);
    hasher.#length = length;
    return hasher;
  }

  /** This hash started again under `domain`, its buffers kept: a hash per call allocates none. */
  reset(domain: Domain): this {
    this.#words.set(INITIAL);
    this.#held = 0;
    this.#length = 0;
    this.#outer = undefined;
    return this.fixed(domain.bytes);
  }

  /** Bytes absorbed so far, the domain's among them. */
  get length(): number {
    return this.#length;
  }

  /** The state after every byte absorbed so far, which must be a whole number of blocks. */
  get state(): Uint8Array {
    if (this.#held !== 0)
      throw new EmbeddedInvariantError("a hash's state is kept between whole blocks only.");
    return this.#digest();
  }

  /** A variable-length part: its length as a big-endian u32, then its bytes. */
  bytes(part: Uint8Array): this {
    const length = new Uint8Array(4);
    new DataView(length.buffer).setUint32(0, part.length);
    return this.fixed(length).fixed(part);
  }

  /** A variable-length part spelled as its UTF-8. */
  text(part: string): this {
    return this.bytes(new TextEncoder().encode(part));
  }

  /** A fixed-width part, or the next bytes of a stream: no length. */
  fixed(part: Uint8Array): this {
    const length = part.length;
    let at = 0;
    this.#length += length;
    const pending = this.#pending;
    if (this.#held > 0) {
      at = Math.min(BLOCK - this.#held, length);
      // A byte loop, not `set` of a subarray: a part crossing a block allocates no view.
      for (let index = 0; index < at; index++) pending[this.#held + index] = part[index] as number;
      this.#held += at;
      if (this.#held < BLOCK) return this;
      this.#block(this.#pendingView(), 0);
      this.#held = 0;
    }
    if (length - at >= BLOCK) {
      const view = new DataView(part.buffer, part.byteOffset, length);
      for (; length - at >= BLOCK; at += BLOCK) this.#block(view, at);
    }
    if (at === 0) pending.set(part);
    else for (let index = at; index < length; index++) pending[index - at] = part[index] as number;
    this.#held = length - at;
    return this;
  }

  finish(): Uint8Array {
    const bitLength = this.#length * 8;
    const pending = this.#pending;
    const view = this.#pendingView();
    pending[this.#held] = 0x80;
    pending.fill(0, this.#held + 1);
    if (this.#held + 9 > BLOCK) {
      this.#block(view, 0);
      pending.fill(0);
    }
    view.setUint32(BLOCK - 8, Math.floor(bitLength / 0x1_0000_0000));
    view.setUint32(BLOCK - 4, bitLength >>> 0);
    this.#block(view, 0);
    this.#held = 0;
    const inner = this.#digest();
    if (this.#outer === undefined) return inner;
    return this.#outer.copy().fixed(inner).finish();
  }

  #pendingView(): DataView {
    return (this.#view ??= new DataView(this.#pending.buffer));
  }

  /** A hash with nothing written: a content domain writes no spelling. */
  static #raw(): Hasher {
    return new Hasher(Domain.FILE);
  }

  #digest(): Uint8Array {
    const out = new Uint8Array(32);
    const words = this.#words;
    for (let index = 0; index < 8; index += 1) {
      const word = words[index] as number;
      out[index * 4] = word >>> 24;
      out[index * 4 + 1] = (word >>> 16) & 0xff;
      out[index * 4 + 2] = (word >>> 8) & 0xff;
      out[index * 4 + 3] = word & 0xff;
    }
    return out;
  }

  // Words are held as int32 (`| 0`): V8 keeps them unboxed, where uint32 (`>>> 0`) past 2^31 is a
  // heap number.
  #block(view: DataView, offset: number): void {
    const schedule = this.#schedule;
    for (let index = 0; index < 16; index += 1) schedule[index] = view.getInt32(offset + index * 4);
    for (let index = 16; index < 64; index += 1) {
      const left = schedule[index - 15] as number;
      const right = schedule[index - 2] as number;
      const s0 = ((left >>> 7) | (left << 25)) ^ ((left >>> 18) | (left << 14)) ^ (left >>> 3);
      const s1 =
        ((right >>> 17) | (right << 15)) ^ ((right >>> 19) | (right << 13)) ^ (right >>> 10);
      schedule[index] =
        ((schedule[index - 16] as number) + s0 + (schedule[index - 7] as number) + s1) | 0;
    }
    const words = this.#words;
    let a = words[0] as number;
    let b = words[1] as number;
    let c = words[2] as number;
    let d = words[3] as number;
    let e = words[4] as number;
    let f = words[5] as number;
    let g = words[6] as number;
    let h = words[7] as number;
    for (let index = 0; index < 64; index += 1) {
      const s1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const choose = (e & f) ^ (~e & g);
      const first = (h + s1 + choose + (ROUND[index] as number) + (schedule[index] as number)) | 0;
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
    words[0] = ((words[0] as number) + a) | 0;
    words[1] = ((words[1] as number) + b) | 0;
    words[2] = ((words[2] as number) + c) | 0;
    words[3] = ((words[3] as number) + d) | 0;
    words[4] = ((words[4] as number) + e) | 0;
    words[5] = ((words[5] as number) + f) | 0;
    words[6] = ((words[6] as number) + g) | 0;
    words[7] = ((words[7] as number) + h) | 0;
  }
}

/** Lowercase hex, the only spelling the product writes. */
export class Hex {
  static encode(this: void, bytes: Uint8Array | ArrayBuffer): string {
    let out = "";
    for (const byte of bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : bytes)
      out += DIGITS[byte] ?? "";
    return out;
  }

  /** Canonical lowercase hex as its bytes, or `undefined` for any other text. */
  static decode(this: void, text: string): Uint8Array | undefined {
    if (!/^(?:[0-9a-f]{2})*$/.test(text)) return undefined;
    const out = new Uint8Array(text.length / 2);
    for (let at = 0; at < out.length; at += 1)
      out[at] = Number.parseInt(text.slice(at * 2, at * 2 + 2), 16);
    return out;
  }
}

const DIGITS = Array.from({ length: 256 }, (_, byte) => byte.toString(16).padStart(2, "0"));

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
