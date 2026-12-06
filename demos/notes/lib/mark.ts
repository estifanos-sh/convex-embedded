/** One arc of a ring, in degrees: 0 is +x, clockwise. */
export interface Arc {
  readonly start: number;
  readonly sweep: number;
}

export interface MarkValue {
  /** An index into `hues` (`lib/theme.ts`). */
  readonly hue: number;
  /** Outermost ring first; the small mark holds two. */
  readonly rings: Arc[][];
}

export type MarkSize = "large" | "small";

/** What a mark stands for: a device (by its key) or a person (by their user id). */
export type MarkSubject = "device" | "person";

/**
 * The geometry of a mark in a 100x100 box (`designs/1205-native/system.md`, Device marks): ring
 * radii, the stroke, the gap between arcs, the centre dot's radius. Ring `k` draws at opacity
 * `1 - 0.18 * k`, the dot at full opacity, all with round caps. The small mark is for under 30pt.
 */
export const geometry = {
  large: { radii: [42, 30, 18], stroke: 7.5, gap: 22, dot: 6 },
  small: { radii: [40, 22], stroke: 11, gap: 34, dot: 7 },
} as const;

const DOMAIN = { device: "convex-embedded-notes/mark\0", person: "convex-embedded-notes/person\0" };

const SYMBOLS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

const ROUNDS = new Int32Array([
  0x428a2f98, 0x71374491, -0x4a3f0431, -0x164a245b, 0x3956c25b, 0x59f111f1, -0x6dc07d5c,
  -0x54e3a12b, -0x27f85568, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, -0x7f214e02,
  -0x6423f959, -0x3e640e8c, -0x1b64963f, -0x1041b87a, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
  0x4a7484aa, 0x5cb0a9dc, 0x76f988da, -0x67c1aeae, -0x57ce3993, -0x4ffcd838, -0x40a68039,
  -0x391ff40d, -0x2a586eb9, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
  0x650a7354, 0x766a0abb, -0x7e3d36d2, -0x6d8dd37b, -0x5d40175f, -0x57e599b5, -0x3db47490,
  -0x3893ae5d, -0x2e6d17e7, -0x2966f9dc, -0x0bf1ca7b, 0x106aa070, 0x19a4c116, 0x1e376c08,
  0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f,
  -0x7b3787ec, -0x7338fdf8, -0x6f410006, -0x5baf9315, -0x41065c09, -0x398e870e,
]);

/**
 * A device's or person's mark: a hue and rings of arcs derived from SHA-256 of its key, identical
 * on every platform so the approval step can compare them. A device's key is its `keys.devices`
 * `device` (64 hex digits) or the same key read from a request text (`docs/spec/sync/keys.yaml`,
 * Texts: 103 Crockford symbols, the spare bits `000`, then the key, then the root prefix and the
 * secret); a person's is their user id's UTF-8.
 */
export class Mark {
  static decode(
    this: void,
    key: string,
    size: MarkSize = "large",
    subject: MarkSubject = "device",
  ): MarkValue | undefined {
    const bytes = subject === "person" ? Mark.utf8(key) : Mark.keyBytes(key);
    if (bytes === undefined) return undefined;
    const h = Mark.sha256(Uint8Array.from([...Mark.utf8(DOMAIN[subject]), ...bytes]));
    const { radii, gap } = geometry[size];
    const rings = radii.map((_, k) => {
      const b = h.subarray(1 + 6 * k, 7 + 6 * k);
      const cuts = 2 + ((b[0] ?? 0) % 3);
      const start = ((b[1] ?? 0) / 256) * 360;
      const weights = Array.from({ length: cuts }, (_, i) => 0.4 + (b[2 + i] ?? 0) / 256);
      const total = weights.reduce((a, w) => a + w, 0);
      const free = 360 - cuts * gap;
      let at = start;
      return weights.map((w) => {
        const sweep = (free * w) / total;
        const arc = { start: at, sweep };
        at += sweep + gap;
        return arc;
      });
    });
    return { hue: (h[0] ?? 0) % 6, rings };
  }

  private static keyBytes(text: string): Uint8Array | undefined {
    const bare = text.replace(/[-\s]/g, "");
    if (/^[0-9a-fA-F]{64}$/.test(bare)) {
      return Uint8Array.from({ length: 32 }, (_, i) => parseInt(bare.slice(2 * i, 2 * i + 2), 16));
    }
    const symbols = bare.toUpperCase().replace(/O/g, "0").replace(/[IL]/g, "1");
    if (symbols.length !== 103) return undefined;
    const bits: number[] = [];
    for (const symbol of symbols) {
      const value = SYMBOLS.indexOf(symbol);
      if (value < 0) return undefined;
      for (let shift = 4; shift >= 0; shift--) bits.push((value >> shift) & 1);
    }
    if (bits[0] !== 0 || bits[1] !== 0 || bits[2] !== 0) return undefined;
    return Uint8Array.from({ length: 32 }, (_, i) => {
      let byte = 0;
      for (let j = 0; j < 8; j++) byte = (byte << 1) | (bits[3 + 8 * i + j] ?? 0);
      return byte;
    });
  }

  private static utf8(text: string): Uint8Array {
    const bytes: number[] = [];
    for (const char of text) {
      const code = char.codePointAt(0) ?? 0;
      if (code < 0x80) bytes.push(code);
      else if (code < 0x800) bytes.push(0xc0 | (code >> 6), 0x80 | (code & 63));
      else if (code < 0x10000)
        bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63));
      else
        bytes.push(
          0xf0 | (code >> 18),
          0x80 | ((code >> 12) & 63),
          0x80 | ((code >> 6) & 63),
          0x80 | (code & 63),
        );
    }
    return Uint8Array.from(bytes);
  }

  /** SHA-256 (FIPS 180-4) in plain JavaScript: Hermes has no `crypto.subtle`. */
  private static sha256(message: Uint8Array): Uint8Array {
    const padded = new Uint8Array(Math.ceil((message.length + 9) / 64) * 64);
    padded.set(message);
    padded[message.length] = 0x80;
    const view = new DataView(padded.buffer);
    view.setUint32(padded.length - 8, Math.floor((message.length * 8) / 2 ** 32));
    view.setUint32(padded.length - 4, (message.length * 8) >>> 0);
    const state = new Int32Array([
      0x6a09e667, -0x4498517b, 0x3c6ef372, -0x5ab00ac6, 0x510e527f, -0x64fa9774, 0x1f83d9ab,
      0x5be0cd19,
    ]);
    const w = new Int32Array(64);
    const rotr = (x: number, n: number): number => (x >>> n) | (x << (32 - n));
    for (let block = 0; block < padded.length; block += 64) {
      for (let i = 0; i < 16; i++) w[i] = view.getInt32(block + 4 * i);
      for (let i = 16; i < 64; i++) {
        const a = w[i - 15] ?? 0;
        const b = w[i - 2] ?? 0;
        const s0 = rotr(a, 7) ^ rotr(a, 18) ^ (a >>> 3);
        const s1 = rotr(b, 17) ^ rotr(b, 19) ^ (b >>> 10);
        w[i] = ((w[i - 16] ?? 0) + s0 + (w[i - 7] ?? 0) + s1) | 0;
      }
      let [a = 0, b = 0, c = 0, d = 0, e = 0, f = 0, g = 0, h = 0] = state;
      for (let i = 0; i < 64; i++) {
        const t1 =
          (h +
            (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) +
            ((e & f) ^ (~e & g)) +
            (ROUNDS[i] ?? 0) +
            (w[i] ?? 0)) |
          0;
        const t2 = ((rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
        h = g;
        g = f;
        f = e;
        e = (d + t1) | 0;
        d = c;
        c = b;
        b = a;
        a = (t1 + t2) | 0;
      }
      [a, b, c, d, e, f, g, h].forEach((x, i) => (state[i] = ((state[i] ?? 0) + x) | 0));
    }
    const out = new Uint8Array(32);
    const result = new DataView(out.buffer);
    state.forEach((x, i) => result.setInt32(4 * i, x));
    return out;
  }
}
