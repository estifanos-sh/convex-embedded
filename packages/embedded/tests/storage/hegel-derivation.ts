import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { ClockTrie, type ContextLeaf } from "../../src/merge/clock";
import {
  compareBytes,
  hex,
  identityKey,
  identityKeyOf,
  lineageKey,
  provisionalKey,
  unhex,
} from "../../src/merge/identity";
import { hashValue } from "../../src/lib/hash";
import { Value } from "../../src/runtime/value";
import { settings } from "../testkit/merge/history";
import { nativeModule } from "../testkit/native";

/**
 * The identity and causal-context derivations, drawn once and derived in both languages: each
 * input either derives the same spelling in TypeScript and Rust or is refused by both. Text is
 * drawn as a repeated run, so its length straddles every bound a derivation enforces.
 */

type Derive = (request: string) => string | null;

const derive = (): Derive => {
  const rust = (nativeModule() as unknown as { testkitMergeDerive?: Derive }).testkitMergeDerive;
  if (rust === undefined) throw new Error("build the native artifact with testkit");
  return rust;
};

const refused = async (run: () => Promise<string>): Promise<string | null> => {
  try {
    return await run();
  } catch {
    return null;
  }
};

const text = (tc: hegel.TestCase, most: number): string => {
  const run = tc.draw(gs.text({ minSize: 1, maxSize: 3 }));
  return run.repeat(tc.draw(gs.integers({ minValue: 0, maxValue: most })));
};

test("identity keys and provisional lineages derive alike in both languages", async () => {
  const rust = derive();
  expect(await identityKeyOf(null)).toBe(rust(JSON.stringify({ kind: "unauthenticated" })));
  await hegel.testAsync(async (tc) => {
    const token = text(tc, 400);
    expect(await refused(() => identityKey(token))).toBe(
      rust(JSON.stringify({ kind: "identityKey", tokenIdentifier: token })),
    );
    const key = tc.draw(gs.binary({ minSize: 32, maxSize: 32 }));
    const [mutationId, table, field] = [text(tc, 50), text(tc, 50), text(tc, 400)];
    const insertOrdinal = tc.draw(gs.integers({ minValue: 0, maxValue: 2 ** 32 + 1 }));
    expect(await refused(() => provisionalKey(key, mutationId, insertOrdinal, table, field))).toBe(
      rust(
        JSON.stringify({
          kind: "provisionalKey",
          identityKey: hex(key),
          mutationId,
          insertOrdinal: `${insertOrdinal}`,
          table,
          field,
        }),
      ),
    );
  }, settings(200));
}, 600_000);

test("lineage keys and context roots derive alike in both languages", async () => {
  const rust = derive();
  await hegel.testAsync(async (tc) => {
    const [table, rowId, field] = [text(tc, 8), text(tc, 8), text(tc, 8)];
    const lineage = await lineageKey({ kind: "final", table, rowId, field });
    expect(lineage).toBe(rust(JSON.stringify({ kind: "lineageKey", table, rowId, field })));
    const drawn = tc.draw(
      gs.arrays(
        gs.tuples(
          gs.binary({ minSize: 16, maxSize: 16 }),
          gs.bigIntegers({ minValue: 0n, maxValue: 2n ** 64n - 1n }),
          gs.bigIntegers({ minValue: 1n, maxValue: 2n ** 64n - 1n }),
        ),
        { maxSize: 24 },
      ),
    );
    const leaves: ContextLeaf[] = [
      ...new Map(
        drawn.map(([actor, counter, height]) => [hex(actor), { actor, counter, height }]),
      ).values(),
    ].sort((left, right) => compareBytes(left.actor, right.actor));
    const epoch = tc.draw(gs.bigIntegers({ minValue: 0n, maxValue: 2n ** 64n - 1n }));
    const root = ClockTrie.of(leaves).root(unhex(lineage), epoch);
    expect(root).toBe(
      rust(
        JSON.stringify({
          kind: "contextRoot",
          table,
          rowId,
          field,
          epoch: `${epoch}`,
          leaves: leaves.map(({ actor, counter, height }) => [
            hex(actor),
            `${counter}`,
            `${height}`,
          ]),
        }),
      ),
    );
    // The persistent trie reaches the batch root one entry at a time, in an order unrelated to
    // its sorted one and through replaced entries.
    let trie = ClockTrie.EMPTY;
    for (const leaf of [...leaves].reverse()) trie = trie.with({ ...leaf, height: 0n });
    for (const leaf of leaves) trie = trie.with(leaf);
    expect(trie.root(unhex(lineage), epoch)).toBe(root);
  }, settings(200));
}, 600_000);

/**
 * The hash both languages take of a Convex value: a drawn document with keys that sort apart by
 * code point and by integer-likeness, and doubles across every range ECMAScript prints
 * differently, hashes alike in TypeScript and Rust.
 */
test("canonical value hashes agree in both languages", async () => {
  const rust = derive();
  const keys = gs.sampledFrom(["a", "b", "10", "2", "0", "é", "😀", "Z", "", "__proto__", "a b"]);
  const numbers = gs.oneOf(
    gs.floats({ allowNan: false, allowInfinity: false }),
    gs.integers({ minValue: Number.MIN_SAFE_INTEGER, maxValue: Number.MAX_SAFE_INTEGER }),
    gs.sampledFrom([1e21, 1e20, 1.5e-7, 1e-6, 123456789012345680000, 0.1, 100, -2.5e-300]),
  );
  const scalar = gs.oneOf<string | number | boolean | null>(
    numbers,
    gs.text({ maxSize: 6 }),
    gs.booleans(),
    gs.just(null),
  );
  await hegel.testAsync(async (tc) => {
    const entries = tc.draw(gs.arrays(gs.tuples(keys, scalar), { maxSize: 8 }));
    const nested = tc.draw(gs.arrays(scalar, { maxSize: 4 }));
    const value = { ...Object.fromEntries(entries), list: nested };
    const json = Value.convexJson(value);
    expect(await hashValue(value)).toBe(
      rust(JSON.stringify({ kind: "canonicalHash", value: json })),
    );
  }, settings(300));
}, 600_000);
