import { EmbeddedInvariantError } from "./error";

export function sha256Text(text: string): string {
  return sha256Bytes(new TextEncoder().encode(text));
}

export function sha256Bytes(bytes: Uint8Array): string {
  return Array.from(sha256Digest(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** The raw 32-byte digest. The hot callers hash bytes into bytes and never want the hex text. */
export function sha256Digest(bytes: Uint8Array): Uint8Array {
  return new Sha256().finish(bytes);
}

const INITIAL = [
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/**
 * A SHA-256 that can stop at a block boundary and resume there: the 32-byte `state` after a
 * prefix whose length is a multiple of 64, and the prefix's length, are all a later digest over a
 * longer input needs of that prefix.
 */
export class Sha256 {
  readonly #words: number[];
  readonly #schedule = new Uint32Array(64);
  #length: number;

  constructor(state?: Uint8Array, length = 0) {
    if (length % 64 !== 0 || (state !== undefined && state.length !== 32)) {
      throw new EmbeddedInvariantError("sha256 resumes only at a block boundary.");
    }
    const view = state === undefined ? undefined : new DataView(state.buffer, state.byteOffset, 32);
    this.#words =
      view === undefined ? [...INITIAL] : INITIAL.map((_, index) => view.getUint32(index * 4));
    this.#length = length;
  }

  /** The state after every block absorbed so far. */
  get state(): Uint8Array {
    const out = new DataView(new ArrayBuffer(32));
    for (const [index, word] of this.#words.entries()) out.setUint32(index * 4, word);
    return new Uint8Array(out.buffer);
  }

  /** Absorb whole blocks; `bytes` must be a multiple of 64 long. */
  absorb(bytes: Uint8Array): this {
    if (bytes.length % 64 !== 0)
      throw new EmbeddedInvariantError("sha256 absorbs whole blocks only.");
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
    for (let offset = 0; offset < bytes.length; offset += 64) this.#block(view, offset);
    this.#length += bytes.length;
    return this;
  }

  /** The digest over everything absorbed and then `rest`. */
  finish(rest: Uint8Array): Uint8Array {
    const whole = rest.length - (rest.length % 64);
    this.absorb(rest.subarray(0, whole));
    const tail = rest.subarray(whole);
    const bitLength = (this.#length + tail.length) * 8;
    const padded = new Uint8Array(Math.ceil((tail.length + 9) / 64) * 64);
    padded.set(tail);
    padded[tail.length] = 0x80;
    const view = new DataView(padded.buffer);
    view.setUint32(padded.length - 8, Math.floor(bitLength / 0x1_0000_0000));
    view.setUint32(padded.length - 4, bitLength >>> 0);
    for (let offset = 0; offset < padded.length; offset += 64) this.#block(view, offset);
    return this.state;
  }

  #block(view: DataView, offset: number): void {
    const schedule = this.#schedule;
    for (let index = 0; index < 16; index += 1) {
      schedule[index] = view.getUint32(offset + index * 4);
    }
    for (let index = 16; index < 64; index += 1) {
      const left = schedule[index - 15] ?? 0;
      const right = schedule[index - 2] ?? 0;
      const s0 = rotateRight(left, 7) ^ rotateRight(left, 18) ^ (left >>> 3);
      const s1 = rotateRight(right, 17) ^ rotateRight(right, 19) ^ (right >>> 10);
      schedule[index] = ((schedule[index - 16] ?? 0) + s0 + (schedule[index - 7] ?? 0) + s1) >>> 0;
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
      const s1 = rotateRight(e, 6) ^ rotateRight(e, 11) ^ rotateRight(e, 25);
      const choose = (e & f) ^ (~e & g);
      const first = (h + s1 + choose + (ROUND[index] ?? 0) + (schedule[index] ?? 0)) >>> 0;
      const s0 = rotateRight(a, 2) ^ rotateRight(a, 13) ^ rotateRight(a, 22);
      const majority = (a & b) ^ (a & c) ^ (b & c);
      const second = (s0 + majority) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + first) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (first + second) >>> 0;
    }
    words[0] = ((words[0] ?? 0) + a) >>> 0;
    words[1] = ((words[1] ?? 0) + b) >>> 0;
    words[2] = ((words[2] ?? 0) + c) >>> 0;
    words[3] = ((words[3] ?? 0) + d) >>> 0;
    words[4] = ((words[4] ?? 0) + e) >>> 0;
    words[5] = ((words[5] ?? 0) + f) >>> 0;
    words[6] = ((words[6] ?? 0) + g) >>> 0;
    words[7] = ((words[7] ?? 0) + h) >>> 0;
  }
}

function rotateRight(value: number, count: number): number {
  return (value >>> count) | (value << (32 - count));
}

const ROUND = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);
