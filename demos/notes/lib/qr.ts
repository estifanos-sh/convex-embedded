/**
 * A QR code of a text, the one encoder the web and React Native demos draw their codes with: the
 * link code, the fingerprint and the locked device's request (docs/spec/sync/keys.yaml, Texts:
 * "a QR carries it as it is"). It follows ISO/IEC 18004 as Project Nayuki's reference encoder
 * does (MIT): alphanumeric mode when every character is in that set, else bytes, the smallest
 * version the text fits at `level`, and the mask of least penalty.
 */
export type Level = "low" | "medium" | "quartile" | "high";

const LEVELS: Record<Level, { readonly index: number; readonly format: number }> = {
  low: { index: 0, format: 1 },
  medium: { index: 1, format: 0 },
  quartile: { index: 2, format: 3 },
  high: { index: 3, format: 2 },
};

// ISO/IEC 18004 Table 9, by level then version (index 0 unused).
const ECC_PER_BLOCK: readonly (readonly number[])[] = [
  [
    -1, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30,
    30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
  ],
  [
    -1, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28,
    28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
  ],
  [
    -1, 13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30,
    30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
  ],
  [
    -1, 17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30,
    30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
  ],
];

const BLOCKS: readonly (readonly number[])[] = [
  [
    -1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14,
    15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25,
  ],
  [
    -1, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23,
    25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49,
  ],
  [
    -1, 1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34,
    34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68,
  ],
  [
    -1, 1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35,
    37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81,
  ],
];

const ALPHANUMERIC = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

function bit(value: number, at: number): boolean {
  return ((value >>> at) & 1) !== 0;
}

/** Product of two elements of GF(2^8) under the QR polynomial 0x11D. */
function times(x: number, y: number): number {
  let z = 0;
  for (let at = 7; at >= 0; at--) {
    z = (z << 1) ^ ((z >>> 7) * 0x11d);
    z ^= ((y >>> at) & 1) * x;
  }
  return z;
}

function divisor(degree: number): number[] {
  const result = Array.from({ length: degree }, () => 0);
  result[degree - 1] = 1;
  let root = 1;
  for (let at = 0; at < degree; at++) {
    for (let index = 0; index < result.length; index++) {
      result[index] = times(result[index] ?? 0, root) ^ (result[index + 1] ?? 0);
    }
    root = times(root, 0x02);
  }
  return result;
}

function remainder(data: readonly number[], by: readonly number[]): number[] {
  const result = by.map(() => 0);
  for (const byte of data) {
    const factor = byte ^ (result.shift() ?? 0);
    result.push(0);
    for (const [at, coefficient] of by.entries())
      result[at] = (result[at] ?? 0) ^ times(coefficient, factor);
  }
  return result;
}

function raw(version: number): number {
  let modules = (16 * version + 128) * version + 64;
  if (version >= 2) {
    const align = Math.floor(version / 7) + 2;
    modules -= (25 * align - 10) * align - 55;
    if (version >= 7) modules -= 36;
  }
  return modules;
}

function capacity(version: number, level: number): number {
  return (
    Math.floor(raw(version) / 8) -
    (ECC_PER_BLOCK[level]?.[version] ?? 0) * (BLOCKS[level]?.[version] ?? 0)
  );
}

/** One QR code: its side in modules, and each module dark or light, row by row. */
export class Qr {
  readonly size: number;
  readonly version: number;
  readonly #dark: boolean[][];
  readonly #fixed: boolean[][];

  constructor(text: string, level: Level = "medium") {
    const { index, format } = LEVELS[level];
    const alphanumeric = /^[0-9A-Z $%*+\-./:]*$/.test(text);
    const bytes = new TextEncoder().encode(text);
    const count = alphanumeric ? text.length : bytes.length;
    let version = 1;
    let bits: number[] = [];
    for (; version <= 40; version++) {
      const width = alphanumeric
        ? version < 10
          ? 9
          : version < 27
            ? 11
            : 13
        : version < 10
          ? 8
          : 16;
      bits = [];
      const put = (value: number, length: number): void => {
        for (let at = length - 1; at >= 0; at--) bits.push((value >>> at) & 1);
      };
      put(alphanumeric ? 0b0010 : 0b0100, 4);
      put(count, width);
      if (alphanumeric) {
        for (let at = 0; at + 1 < text.length; at += 2)
          put(
            ALPHANUMERIC.indexOf(text.charAt(at)) * 45 + ALPHANUMERIC.indexOf(text.charAt(at + 1)),
            11,
          );
        if (text.length % 2 === 1) put(ALPHANUMERIC.indexOf(text.charAt(text.length - 1)), 6);
      } else for (const byte of bytes) put(byte, 8);
      if (bits.length <= capacity(version, index) * 8) break;
    }
    if (version > 40) version = 40;
    this.version = version;
    this.size = version * 4 + 17;
    const room = capacity(version, index) * 8;
    for (let at = 0; at < 4 && bits.length < room; at++) bits.push(0);
    while (bits.length % 8 !== 0) bits.push(0);
    const data: number[] = [];
    for (let at = 0; at < bits.length; at += 8)
      data.push(bits.slice(at, at + 8).reduce((byte, value) => (byte << 1) | value, 0));
    for (let pad = 0xec; data.length < room / 8; pad ^= 0xec ^ 0x11) data.push(pad);

    this.#dark = Array.from({ length: this.size }, () =>
      Array.from({ length: this.size }, () => false),
    );
    this.#fixed = Array.from({ length: this.size }, () =>
      Array.from({ length: this.size }, () => false),
    );
    this.#patterns();
    this.#version();
    this.#format(format, 0);
    this.#place(this.#interleave(data, index));
    let best = 0;
    let least = Infinity;
    for (let mask = 0; mask < 8; mask++) {
      this.#mask(mask);
      this.#format(format, mask);
      const penalty = this.#penalty();
      if (penalty < least) {
        least = penalty;
        best = mask;
      }
      this.#mask(mask);
    }
    this.#mask(best);
    this.#format(format, best);
  }

  /** Whether the module at column `x`, row `y` is dark. */
  dark(x: number, y: number): boolean {
    return this.#dark[y]?.[x] === true;
  }

  /** Whether the module at `x`, `y` is part of a finder pattern, which a styled code draws whole. */
  finder(x: number, y: number): boolean {
    const near = (at: number) => at < 8 || at >= this.size - 8;
    return x < 8 ? y < 8 || y >= this.size - 8 : near(x) && y < 8;
  }

  #set(x: number, y: number, dark: boolean): void {
    const row = this.#dark[y];
    const fixed = this.#fixed[y];
    if (row === undefined || fixed === undefined || x < 0 || x >= this.size) return;
    row[x] = dark;
    fixed[x] = true;
  }

  #patterns(): void {
    for (let at = 0; at < this.size; at++) {
      this.#set(6, at, at % 2 === 0);
      this.#set(at, 6, at % 2 === 0);
    }
    for (const [x, y] of [
      [3, 3],
      [this.size - 4, 3],
      [3, this.size - 4],
    ] as const)
      for (let dy = -4; dy <= 4; dy++)
        for (let dx = -4; dx <= 4; dx++) {
          const distance = Math.max(Math.abs(dx), Math.abs(dy));
          if (x + dx >= 0 && y + dy >= 0)
            this.#set(x + dx, y + dy, distance !== 2 && distance !== 4);
        }
    const positions = this.#alignments();
    const last = positions.length - 1;
    for (const [i, x] of positions.entries())
      for (const [j, y] of positions.entries()) {
        if ((i === 0 && j === 0) || (i === 0 && j === last) || (i === last && j === 0)) continue;
        for (let dy = -2; dy <= 2; dy++)
          for (let dx = -2; dx <= 2; dx++)
            this.#set(x + dx, y + dy, Math.max(Math.abs(dx), Math.abs(dy)) !== 1);
      }
  }

  #alignments(): number[] {
    if (this.version === 1) return [];
    const count = Math.floor(this.version / 7) + 2;
    const step = this.version === 32 ? 26 : Math.ceil((this.version * 4 + 4) / (count * 2 - 2)) * 2;
    const result = [6];
    for (let at = this.size - 7; result.length < count; at -= step) result.splice(1, 0, at);
    return result;
  }

  #format(level: number, mask: number): void {
    const data = (level << 3) | mask;
    let rem = data;
    for (let at = 0; at < 10; at++) rem = (rem << 1) ^ ((rem >>> 9) * 0x537);
    const bits = ((data << 10) | rem) ^ 0x5412;
    for (let at = 0; at <= 5; at++) this.#set(8, at, bit(bits, at));
    this.#set(8, 7, bit(bits, 6));
    this.#set(8, 8, bit(bits, 7));
    this.#set(7, 8, bit(bits, 8));
    for (let at = 9; at < 15; at++) this.#set(14 - at, 8, bit(bits, at));
    for (let at = 0; at < 8; at++) this.#set(this.size - 1 - at, 8, bit(bits, at));
    for (let at = 8; at < 15; at++) this.#set(8, this.size - 15 + at, bit(bits, at));
    this.#set(8, this.size - 8, true);
  }

  #version(): void {
    if (this.version < 7) return;
    let rem = this.version;
    for (let at = 0; at < 12; at++) rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25);
    const bits = (this.version << 12) | rem;
    for (let at = 0; at < 18; at++) {
      const a = this.size - 11 + (at % 3);
      const b = Math.floor(at / 3);
      this.#set(a, b, bit(bits, at));
      this.#set(b, a, bit(bits, at));
    }
  }

  #interleave(data: readonly number[], level: number): number[] {
    const blocks = BLOCKS[level]?.[this.version] ?? 1;
    const ecc = ECC_PER_BLOCK[level]?.[this.version] ?? 0;
    const codewords = Math.floor(raw(this.version) / 8);
    const short = blocks - (codewords % blocks);
    const length = Math.floor(codewords / blocks);
    const by = divisor(ecc);
    const all: number[][] = [];
    for (let at = 0, k = 0; at < blocks; at++) {
      const block = data.slice(k, k + length - ecc + (at < short ? 0 : 1));
      k += block.length;
      const check = remainder(block, by);
      if (at < short) block.push(0);
      all.push([...block, ...check]);
    }
    const result: number[] = [];
    for (let i = 0; i < (all[0]?.length ?? 0); i++)
      for (const [j, block] of all.entries())
        if (i !== length - ecc || j >= short) result.push(block[i] ?? 0);
    return result;
  }

  #place(data: readonly number[]): void {
    let at = 0;
    for (let right = this.size - 1; right >= 1; right -= 2) {
      if (right === 6) right = 5;
      for (let vertical = 0; vertical < this.size; vertical++)
        for (let j = 0; j < 2; j++) {
          const x = right - j;
          const y = ((right + 1) & 2) === 0 ? this.size - 1 - vertical : vertical;
          const row = this.#dark[y];
          if (row === undefined || this.#fixed[y]?.[x] === true || at >= data.length * 8) continue;
          row[x] = bit(data[at >>> 3] ?? 0, 7 - (at & 7));
          at++;
        }
    }
  }

  #mask(mask: number): void {
    for (let y = 0; y < this.size; y++)
      for (let x = 0; x < this.size; x++) {
        const row = this.#dark[y];
        if (row === undefined || this.#fixed[y]?.[x] === true) continue;
        const flip = [
          (x + y) % 2 === 0,
          y % 2 === 0,
          x % 3 === 0,
          (x + y) % 3 === 0,
          (Math.floor(x / 3) + Math.floor(y / 2)) % 2 === 0,
          ((x * y) % 2) + ((x * y) % 3) === 0,
          (((x * y) % 2) + ((x * y) % 3)) % 2 === 0,
          (((x + y) % 2) + ((x * y) % 3)) % 2 === 0,
        ][mask];
        if (flip === true) row[x] = !row[x];
      }
  }

  /** ISO/IEC 18004's penalty: runs of five or more, 2×2 blocks, finder-like runs, and balance. */
  #penalty(): number {
    let score = 0;
    let dark = 0;
    const line = (read: (at: number) => boolean): void => {
      let run = 1;
      const seen: boolean[] = [];
      for (let at = 0; at < this.size; at++) {
        const value = read(at);
        seen.push(value);
        if (at > 0 && value === read(at - 1)) {
          run++;
          if (run === 5) score += 3;
          else if (run > 5) score++;
        } else run = 1;
      }
      const pattern = [true, false, true, true, true, false, true];
      for (let at = 0; at + 7 <= seen.length; at++) {
        if (!pattern.every((value, k) => seen[at + k] === value)) continue;
        const before = seen.slice(Math.max(0, at - 4), at);
        const after = seen.slice(at + 7, at + 11);
        if (
          (at < 4 || before.every((value) => !value)) &&
          (at + 11 > seen.length || after.every((value) => !value))
        )
          score += 40;
      }
    };
    for (let y = 0; y < this.size; y++) line((x) => this.dark(x, y));
    for (let x = 0; x < this.size; x++) line((y) => this.dark(x, y));
    for (let y = 0; y < this.size; y++)
      for (let x = 0; x < this.size; x++) {
        const value = this.dark(x, y);
        if (value) dark++;
        if (
          x + 1 < this.size &&
          y + 1 < this.size &&
          value === this.dark(x + 1, y) &&
          value === this.dark(x, y + 1) &&
          value === this.dark(x + 1, y + 1)
        )
          score += 3;
      }
    const total = this.size * this.size;
    score += Math.max(0, Math.ceil(Math.abs(dark * 20 - total * 10) / total) - 1) * 10;
    return score;
  }
}
