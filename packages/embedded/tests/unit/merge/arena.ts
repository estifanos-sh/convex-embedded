import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { Arena, Finding, type ArenaRecord } from "../../../src/component/merge/arena";
import { sha256Text } from "../../../src/lib/sha";
import { FieldEngine } from "../../../src/component/merge/engine";
import { Frame } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";

/** A deterministic stream of 32-bit values. */
class Random {
  #state: number;

  constructor(seed: number) {
    this.#state = seed;
  }

  next(bound: number): number {
    this.#state = (Math.imul(this.#state, 1_103_515_245) + 12_345) >>> 0;
    return this.#state % bound;
  }
}

const records = (count: number): ArenaRecord[] =>
  Array.from({ length: count }, (_, index) => ({
    id: `${(index % 7).toString(16).padStart(32, "0")}:${index}`,
    height: BigInt(index + 1),
    root: sha256Text(`root:${index}`),
    frame: sha256Text(`frame:${index}`),
  }));

/** A page store that applies each fold the way the component does: add pages, retire replaced. */
class Store {
  readonly pages = new Map<string, ArrayBuffer>();
  groups = "";

  load = async (digest: string) => this.pages.get(digest);

  async insert(batch: readonly ArenaRecord[]): Promise<void> {
    const next = await Arena.insert(this.groups, batch, this.load);
    const kept = new Set(next.pages.map((page) => page.digest));
    for (const digest of next.replaced) if (!kept.has(digest)) this.pages.delete(digest);
    for (const page of next.pages) this.pages.set(page.digest, page.bytes);
    this.groups = next.groups;
  }
}

const sorted = (list: readonly ArenaRecord[]) =>
  list.toSorted((left, right) => (left.id < right.id ? -1 : 1));

describe("shadow arena", () => {
  const all = records(2_000);

  test.each([1, 2, 3, 4])(
    "every delivery order and fold cadence of one group set publishes one root (seed %i)",
    async (seed) => {
      const random = new Random(seed);
      const order = all
        .map((record) => ({ record, key: random.next(2 ** 30) }))
        .toSorted((left, right) => left.key - right.key)
        .map(({ record }) => record);
      const store = new Store();
      for (let at = 0; at < order.length;) {
        const size = 1 + random.next(64);
        await store.insert(order.slice(at, at + size));
        at += size;
      }
      const scratch = new Store();
      await scratch.insert(all);
      expect(store.groups).toBe(scratch.groups);
      expect([...store.pages.keys()].toSorted()).toEqual([...scratch.pages.keys()].toSorted());
      expect(sorted(await Arena.records(store.groups, store.load))).toEqual(sorted(all));
    },
  );

  test("a record the arena already holds is a finding", async () => {
    const store = new Store();
    await store.insert(all.slice(0, 10));
    await expect(store.insert(all.slice(9, 11))).rejects.toThrow(Finding);
  });

  test("corrupt, truncated, swapped or missing pages are refused, never read", async () => {
    const base = new Store();
    await base.insert(all.slice(0, 300));
    const digests = [...base.pages.keys()].toSorted();
    const random = new Random(7);
    for (let round = 0; round < 400; round += 1) {
      const pages = new Map(base.pages);
      const target = digests[random.next(digests.length)] ?? "";
      const bytes = new Uint8Array(pages.get(target) ?? new ArrayBuffer(0));
      switch (random.next(4)) {
        case 0: {
          const flipped = bytes.slice();
          const at = random.next(flipped.length);
          flipped[at] = (flipped[at] ?? 0) ^ (1 + random.next(255));
          pages.set(target, flipped.buffer);
          break;
        }
        case 1:
          pages.set(target, bytes.slice(0, random.next(bytes.length)).buffer);
          break;
        case 2: {
          const other = digests.find((digest) => digest !== target) ?? target;
          pages.set(target, pages.get(other) ?? new ArrayBuffer(0));
          break;
        }
        default:
          pages.delete(target);
      }
      const load = async (digest: string) => pages.get(digest);
      await expect(Arena.records(base.groups, load), `round ${round}`).rejects.toThrow(Finding);
    }
  });
});

describe("shadow values index against State, across the cell and map protocol cases", () => {
  const corpus: Record<string, { field?: string; groups?: string[] }> = JSON.parse(
    readFileSync(
      new URL("../../../../../protocol/merge/cases-frames.json", import.meta.url),
      "utf8",
    ),
  );
  const cases = Object.entries(corpus).filter(
    ([name, entry]) => /^(cell|map)\//.test(name) && entry.groups !== undefined,
  );

  // Group visibility is not kept by this index yet: a case that hides a group has no index.
  const hiding = [
    "cell/hidden-winner-falls-back.json",
    "map/retract-all-active.json",
    "map/retraction-coverage-frozen.json",
  ];

  test("every cell and map case is indexed or names why not", async () => {
    expect(cases).toHaveLength(9);
    for (const [name, entry] of cases) {
      const frames = (entry.groups ?? []).map((frame) => Frame.decode(unhex(frame)));
      const indexed = await Arena.values(
        "",
        frames.map((frame) => ({ frame, height: Arena.record(frame).height })),
        async () => undefined,
      );
      expect(indexed === undefined, name).toBe(hiding.includes(name));
    }
  });

  test.each(cases.filter(([name]) => !hiding.includes(name)))("%s", async (_, entry) => {
    const frames = (entry.groups ?? []).map((frame) => Frame.decode(unhex(frame)));
    const engine = new FieldEngine(frames[0]?.epoch ?? 0n);
    for (const frame of frames) engine.import(frame.bytes.slice().buffer);
    const table = engine.materialized("doc").table;
    const pages = new Map<string, ArrayBuffer>();
    const load = async (digest: string) => pages.get(digest);
    // Folded in every cut a fold could land on: the index after each prefix, then the rest.
    for (let cut = 0; cut <= frames.length; cut += 1) {
      let root = "";
      pages.clear();
      for (const part of [frames.slice(0, cut), frames.slice(cut)]) {
        const next = await Arena.values(
          root,
          part.map((frame) => ({ frame, height: Arena.record(frame).height })),
          load,
        );
        if (next === undefined) throw new Error("the index refused a cell or map case");
        for (const page of next.pages) pages.set(page.digest, page.bytes);
        root = next.root;
      }
      const observed = await Arena.observations(root, load);
      const expected: Record<string, unknown> = {};
      for (const [container, observation] of Object.entries(table)) {
        if (observation.kind === "map" || observation.kind === "cell") {
          expected[container] = observation;
        }
        if (observation.kind === "map" && observation.entries.length === 0) {
          delete expected[container];
        }
        if (observation.kind === "cell" && !observation.assigned) delete expected[container];
      }
      expect(observed, `cut ${cut}`).toEqual(expected);
    }
  });
});
