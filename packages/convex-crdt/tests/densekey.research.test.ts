import { describe, expect, it } from "vitest";

/**
 * Attacks COLLECTION.md §14.T4 — replacing origin-reference placement with self-describing dense
 * order keys, so retention can never be transitive. T4 is the only open item that changes the wire
 * format, and the dense-key families have documented growth pathologies. This measures them.
 *
 * Research only: pins no law, not a corpus subject.
 */

const BASE0 = 16;
const BOUNDARY = 10;
const baseAt = (depth: number) => BASE0 << depth;

let seed = 0x2f6f2b1;
const rnd = (n: number) => {
  seed = (seed * 1103515245 + 12345) & 0x7fffffff;
  return n <= 0 ? 0 : seed % n;
};

/** LSEQ: doubling base per level, boundary+ on even depths and boundary- on odd. */
function alloc(p: number[], q: number[]): number[] {
  const out: number[] = [];
  for (let d = 0; ; d++) {
    const lo = p[d] ?? 0;
    const hi = q[d] ?? baseAt(d);
    if (hi - lo > 1) {
      const room = hi - lo - 1;
      const step = 1 + rnd(Math.min(BOUNDARY, room));
      out.push(d % 2 === 0 ? lo + step : hi - step);
      return out;
    }
    out.push(lo);
  }
}

const START: number[] = [];
const END: number[] = [baseAt(0)];

/** Insert n elements under one placement pattern; report the key-depth distribution. */
function run(n: number, pattern: "append" | "prepend" | "samePosition" | "random") {
  const keys: number[][] = [];
  const cmp = (a: number[], b: number[]) => {
    for (let i = 0; i < Math.max(a.length, b.length); i++) {
      const x = a[i] ?? -1, y = b[i] ?? -1;
      if (x !== y) return x - y;
    }
    return 0;
  };
  for (let i = 0; i < n; i++) {
    let p: number[], q: number[];
    if (pattern === "append") { p = keys.length ? keys[keys.length - 1] : START; q = END; }
    else if (pattern === "prepend") { p = START; q = keys.length ? keys[0] : END; }
    else if (pattern === "samePosition") {
      // Every writer targets the same gap — the documented worst case.
      p = keys.length ? keys[0] : START;
      q = keys.length > 1 ? keys[1] : END;
    } else {
      const at = rnd(keys.length + 1);
      p = at === 0 ? START : keys[at - 1];
      q = at === keys.length ? END : keys[at];
    }
    const k = alloc(p, q);
    keys.push(k);
    keys.sort(cmp);
  }
  const depths = keys.map((k) => k.length);
  return {
    max: Math.max(...depths),
    mean: depths.reduce((a, b) => a + b, 0) / depths.length,
    // stated assumption: 1 byte digit + 2 byte interned actor per level
    maxBytes: Math.max(...depths) * 3,
    meanBytes: (depths.reduce((a, b) => a + b, 0) / depths.length) * 3,
  };
}

describe("§14.T4 — dense order key growth", () => {
  const N = 4000;

  it("sequential typing stays shallow — the common path is cheap", () => {
    const r = run(N, "append");
    expect(r.max).toBeLessThan(12);
    console.log(`append       max=${r.max} mean=${r.mean.toFixed(1)} → ~${r.meanBytes.toFixed(0)}B mean, ${r.maxBytes}B max`);
  });

  it("prepending stays shallow too — the boundary strategy is what buys this", () => {
    const r = run(N, "prepend");
    expect(r.max).toBeLessThan(20);
    console.log(`prepend      max=${r.max} mean=${r.mean.toFixed(1)} → ~${r.meanBytes.toFixed(0)}B mean, ${r.maxBytes}B max`);
  });

  it("random editing stays shallow", () => {
    const r = run(N, "random");
    expect(r.max).toBeLessThan(20);
    console.log(`random       max=${r.max} mean=${r.mean.toFixed(1)} → ~${r.meanBytes.toFixed(0)}B mean, ${r.maxBytes}B max`);
  });

  it("sustained insertion at one position is NOT distinctly worse than appending", () => {
    const small = run(500, "samePosition");
    const large = run(N, "samePosition");
    console.log(`samePos@500  max=${small.max} mean=${small.mean.toFixed(1)} → ~${small.meanBytes.toFixed(0)}B mean, ${small.maxBytes}B max`);
    console.log(`samePos@${N} max=${large.max} mean=${large.mean.toFixed(1)} → ~${large.meanBytes.toFixed(0)}B mean, ${large.maxBytes}B max`);
    // Depth climbs with volume rather than settling — but appending does the same, so the
    // concurrency pathology is not what dominates. Document size is.
    expect(large.max).toBeGreaterThan(small.max);
    expect(Math.abs(large.mean - run(N, "append").mean)).toBeLessThan(2);
  });

  it("compares against the origin-reference baseline it would replace", () => {
    // Origin placement is a fixed 25-byte OperationId per element, whatever the pattern.
    const baseline = 25;
    const typing = run(N, "append").meanBytes;
    const worst = run(N, "samePosition").meanBytes;
    console.log(`baseline (origin ref) = ${baseline}B fixed | dense typing ≈ ${typing.toFixed(0)}B | dense worst ≈ ${worst.toFixed(0)}B`);
    // Dense keys are MORE expensive than the origin reference they would replace, and unlike it they
    // grow with document size. T4 is not a free simplification: it trades a larger per-live-element
    // cost for the ability to delete dead elements at all.
    expect(typing).toBeGreaterThan(baseline);
  });
});
