import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { canonicalJson } from "../../src/lib/hash";
import { DIFF_HUNKS, Diff, type Change } from "../../src/merge/diff";
import { settings } from "../testkit/merge/history";

const alphabet = ["a", "b", "c", " ", "é", "😀", "\u{10ffff}"] as const;
const scalar = gs.sampledFrom<string>([...alphabet]);
const text = (maxSize: number) =>
  gs.arrays(scalar, { maxSize }).map((scalars: string[]) => scalars.join(""));

/** A text's changes applied to it: every splice names base scalar indexes, in ascending order. */
function spliced(base: string, changes: readonly Change[]): string {
  const scalars = Array.from(base);
  const splices = changes.flatMap((change) => (change.type === "splice" ? [change] : []));
  for (const splice of splices.toReversed())
    scalars.splice(splice.index, splice.remove, ...Array.from(splice.insert));
  return scalars.join("");
}

test("a text diff's splices turn its base into the written text, in order and apart", async () => {
  await hegel.testAsync(async (tc) => {
    const base = tc.draw(text(40));
    const written = tc.draw(
      gs.oneOf(
        text(40),
        gs
          .tuples(gs.integers({ minValue: 0, maxValue: 40 }), text(6), text(6))
          .map(([at, cut, add]: [number, string, string]) => {
            const scalars = Array.from(base);
            const index = Math.min(at, scalars.length);
            scalars.splice(index, Array.from(cut).length, ...Array.from(add));
            return scalars.join("");
          }),
      ),
    );
    const diff = new Diff("text", base, written);
    expect(spliced(base, diff.changes)).toBe(written);
    expect(diff.changes.length).toBeLessThanOrEqual(DIFF_HUNKS);
    expect(diff.empty).toBe(base === written);
    let end = -1;
    for (const change of diff.changes) {
      if (change.type !== "splice") return expect.unreachable("a text diff splices");
      expect(change.index).toBeGreaterThan(end);
      expect(change.remove + Array.from(change.insert).length).toBeGreaterThan(0);
      end = change.index + change.remove - 1;
    }
  }, settings(400));
});

test("a text diff changes no more scalars than the splice that wrote it", async () => {
  await hegel.testAsync(async (tc) => {
    const base = Array.from(tc.draw(text(40)));
    const index = tc.draw(gs.integers({ minValue: 0, maxValue: base.length }));
    const remove = tc.draw(gs.integers({ minValue: 0, maxValue: base.length - index }));
    const insert = tc.draw(text(8));
    const written = base.toSpliced(index, remove, ...Array.from(insert));
    const diff = new Diff("text", base.join(""), written.join(""));
    const changed = diff.changes.reduce(
      (total, change) =>
        total + (change.type === "splice" ? change.remove + Array.from(change.insert).length : 0),
      0,
    );
    expect(changed).toBeLessThanOrEqual(remove + Array.from(insert).length);
  }, settings(400));
});

/**
 * A keystroke anywhere in a text costs one scan of it and one splice: the counted work grows with
 * the text no faster than its length, at 1x and 10x, and a rewrite of the whole text stays linear.
 */
test("a keystroke's diff spends work linear in the text and one splice", async () => {
  await hegel.testAsync(async (tc) => {
    const unit = tc.draw(gs.integers({ minValue: 200, maxValue: 400 }));
    const where = tc.draw(gs.integers({ minValue: 0, maxValue: 1000 })) / 1000;
    const typed = tc.draw(scalar);
    const seed = tc.draw(text(16)) || "ab";
    const cost = (size: number) => {
      const base = Array.from(seed.repeat(Math.ceil(size / Array.from(seed).length))).slice(
        0,
        size,
      );
      const at = Math.floor(where * size);
      const diff = new Diff("text", base.join(""), base.toSpliced(at, 0, typed).join(""));
      expect(diff.changes).toHaveLength(1);
      return diff.work;
    };
    const small = cost(unit);
    const large = cost(unit * 10);
    expect(large).toBeLessThanOrEqual(10 * small + 64);
    const rewrite = (size: number) => {
      const base = "a".repeat(size);
      const diff = new Diff("text", base, "b".repeat(size));
      expect(spliced(base, diff.changes)).toBe("b".repeat(size));
      return diff.work;
    };
    expect(rewrite(unit * 10)).toBeLessThanOrEqual(11 * rewrite(unit));
    expect(rewrite(unit)).toBeLessThanOrEqual(40 * unit);
  }, settings(40));
});

test("a count diff is the written value's delta, and refuses a non-integer", async () => {
  await hegel.testAsync(async (tc) => {
    const base = tc.draw(gs.integers({ minValue: -1_000_000, maxValue: 1_000_000 }));
    const written = tc.draw(gs.integers({ minValue: -1_000_000, maxValue: 1_000_000 }));
    const diff = new Diff("count", base, written);
    const delta = diff.changes.reduce(
      (total, change) => total + (change.type === "delta" ? change.delta : 0n),
      0n,
    );
    expect(BigInt(base) + delta).toBe(BigInt(written));
    expect(diff.changes.length).toBe(base === written ? 0 : 1);
    expect(() => new Diff("count", base, written + 0.5)).toThrow(/an integer/);
  }, settings(200));
});

const member = gs.oneOf<unknown>(
  gs.sampledFrom(["x", "y", "z"]),
  gs.integers({ minValue: 0, maxValue: 3 }),
  gs.just({ a: 1 }),
);

test("a set diff adds and retracts exactly the members that changed, in canonical order", async () => {
  await hegel.testAsync(async (tc) => {
    const base = tc.draw(gs.arrays(member, { maxSize: 6 }));
    const written = tc.draw(gs.arrays(member, { maxSize: 6 }));
    const diff = new Diff("set", base, written);
    const held = new Map(base.map((value) => [canonicalJson(value), value]));
    for (const change of diff.changes) {
      if (change.type !== "member") return expect.unreachable("a set diff names members");
      const key = canonicalJson(change.value);
      expect(held.has(key)).toBe(!change.add);
      if (change.add) held.set(key, change.value);
      else held.delete(key);
    }
    expect([...held.keys()].toSorted()).toEqual(
      [...new Set(written.map((value) => canonicalJson(value)))].toSorted(),
    );
    const keys = diff.changes.map((change) =>
      change.type === "member" ? canonicalJson(change.value) : "",
    );
    expect(keys).toEqual(keys.toSorted());
  }, settings(300));
});

test("a document diff assigns each changed key and retracts each dropped one", async () => {
  await hegel.testAsync(async (tc) => {
    const entries = gs.arrays(gs.tuples(gs.sampledFrom(["a", "b", "c", "d"]), member), {
      maxSize: 4,
    });
    const base = Object.fromEntries(tc.draw(entries));
    const written = Object.fromEntries(tc.draw(entries));
    const diff = new Diff("doc", base, written);
    const next: Record<string, unknown> = { ...base };
    for (const change of diff.changes) {
      if (change.type !== "key") return expect.unreachable("a document diff names keys");
      if (change.value === undefined) {
        expect(Object.hasOwn(base, change.key)).toBe(true);
        delete next[change.key];
      } else {
        expect(canonicalJson(base[change.key] ?? null)).not.toBe(
          Object.hasOwn(base, change.key) ? canonicalJson(change.value) : "",
        );
        next[change.key] = change.value;
      }
    }
    expect(canonicalJson(next)).toBe(canonicalJson(written));
  }, settings(300));
});
