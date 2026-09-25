import { describe, expect, test } from "vitest";

import {
  Arena,
  Finding,
  RANGES,
  type ArenaLeaf,
  type ArenaRead,
  type ArenaRecord,
} from "../../../src/component/merge/arena";
import { sha256Text } from "../../../src/lib/sha";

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

/** Leaf pages keyed by position, applied the way the component writes a fold: rewrite, drop. */
class Store {
  readonly pages = new Map<string, ArrayBuffer>();
  directory: readonly ArenaLeaf[] = [];
  root = Arena.root([]);
  ranges = 0;

  read: ArenaRead = async (ranges) => {
    this.ranges += ranges.length;
    const out = new Map<string, ArrayBuffer>();
    for (const [first, last] of ranges) {
      for (const [position, bytes] of this.pages) {
        if (position >= first && position <= last) out.set(position, bytes);
      }
    }
    return out;
  };

  async insert(batch: readonly ArenaRecord[]): Promise<void> {
    this.apply(await Arena.insert(this.directory, batch, this.read));
  }

  apply(next: Awaited<ReturnType<typeof Arena.update>>): void {
    for (const position of next.removed) this.pages.delete(position);
    for (const [position, bytes] of next.written) this.pages.set(position, bytes.slice().buffer);
    this.directory = next.directory;
    this.root = next.root;
  }
}

const sorted = (list: readonly ArenaRecord[]) =>
  list.toSorted((left, right) => (left.id < right.id ? -1 : 1));

const shuffled = <T>(list: readonly T[], random: Random): T[] =>
  list
    .map((item) => ({ item, key: random.next(2 ** 30) }))
    .toSorted((left, right) => left.key - right.key)
    .map(({ item }) => item);

const bytes = (pages: ReadonlyMap<string, ArrayBuffer>) =>
  [...pages]
    .map(([position, held]) => [position, [...new Uint8Array(held)]] as const)
    .toSorted(([left], [right]) => (left < right ? -1 : 1));

describe("arena", () => {
  const all = records(2_000);

  test.each([1, 2, 3, 4])(
    "every delivery order and fold cadence of one group set publishes one root and one page set (seed %i)",
    async (seed) => {
      const random = new Random(seed);
      const order = shuffled(all, random);
      const store = new Store();
      for (let at = 0; at < order.length;) {
        const size = 1 + random.next(64);
        await store.insert(order.slice(at, at + size));
        at += size;
      }
      const scratch = new Store();
      await scratch.insert(all);
      expect(store.root).toBe(scratch.root);
      expect(bytes(store.pages)).toEqual(bytes(scratch.pages));
      expect(sorted(await Arena.records(store.directory, store.read))).toEqual(sorted(all));
      expect(store.directory.length).toBeGreaterThan(8);
    },
  );

  test("the shape follows the entry set: dropping entries merges leaves back to where they began", async () => {
    const random = new Random(9);
    const keys = Array.from({ length: 3_000 }, (_, index) => `key-${index}`);
    const store = new Store();
    const small = new Store();
    const assign = (list: readonly string[]) =>
      new Map(list.map((key) => [key, () => `value-${key}`] as const));
    const drop = (list: readonly string[]) =>
      new Map(list.map((key) => [key, () => undefined] as const));
    small.apply(await Arena.update(small.directory, assign(keys.slice(0, 100)), small.read));
    store.apply(await Arena.update(store.directory, assign(keys), store.read));
    const gone = shuffled(keys.slice(100), random);
    for (let at = 0; at < gone.length;) {
      const size = 1 + random.next(400);
      store.apply(await Arena.update(store.directory, drop(gone.slice(at, at + size)), store.read));
      at += size;
      await Arena.entries(store.directory, store.read);
    }
    expect(store.root).toBe(small.root);
    expect(bytes(store.pages)).toEqual(bytes(small.pages));
  });

  test("the shape follows entry bytes too: values shrinking in place merge leaves a byte bound split", async () => {
    const keys = Array.from({ length: 60 }, (_, index) => `key-${index}`);
    const valued = (value: string) => new Map(keys.map((key) => [key, () => value] as const));
    const store = new Store();
    const small = new Store();
    store.apply(await Arena.update(store.directory, valued("x".repeat(1_000)), store.read));
    expect(store.directory.length).toBeGreaterThan(1);
    store.apply(await Arena.update(store.directory, valued("v"), store.read));
    small.apply(await Arena.update(small.directory, valued("v"), small.read));
    expect(store.root).toBe(small.root);
    expect(bytes(store.pages)).toEqual(bytes(small.pages));
  });

  test("a fold reads its touched leaves in at most RANGES ranges, however many it touches", async () => {
    const store = new Store();
    await store.insert(all);
    let next = all.length;
    for (const touched of [1, 10, 100, 1_000]) {
      store.ranges = 0;
      await store.insert(records(next + touched).slice(next));
      next += touched;
      expect(store.ranges).toBeLessThanOrEqual(RANGES);
    }
  });

  test("ranges cover every wanted position, and only those when the budget allows", () => {
    const random = new Random(3);
    for (let round = 0; round < 500; round += 1) {
      const order = Array.from({ length: 1 + random.next(300) }, (_, index) =>
        index.toString(2).padStart(10, "0"),
      );
      const wanted = new Set(order.filter(() => random.next(4) === 0));
      const limit = 1 + random.next(8);
      const ranges = Arena.ranges(order, wanted, limit);
      expect(ranges.length).toBeLessThanOrEqual(limit);
      const covered = order.filter((position) =>
        ranges.some(([first, last]) => position >= first && position <= last),
      );
      for (const position of wanted) expect(covered).toContain(position);
      if (wanted.size <= limit) expect(covered.length).toBe(wanted.size);
    }
  });

  test("a record the arena already holds is a finding", async () => {
    const store = new Store();
    await store.insert(all.slice(0, 10));
    await expect(store.insert(all.slice(9, 11))).rejects.toThrow(Finding);
  });

  test("corrupt, truncated, swapped or missing leaves and a corrupt directory are refused, never read", async () => {
    const base = new Store();
    await base.insert(all.slice(0, 600));
    const positions = [...base.pages.keys()].toSorted();
    const random = new Random(7);
    for (let round = 0; round < 400; round += 1) {
      const pages = new Map(base.pages);
      const target = positions[random.next(positions.length)] ?? "";
      const held = new Uint8Array(pages.get(target) ?? new ArrayBuffer(0));
      switch (random.next(4)) {
        case 0: {
          const flipped = held.slice();
          const at = random.next(flipped.length);
          flipped[at] = (flipped[at] ?? 0) ^ (1 + random.next(255));
          pages.set(target, flipped.buffer);
          break;
        }
        case 1:
          pages.set(target, held.slice(0, random.next(held.length)).buffer);
          break;
        case 2: {
          const other = positions.find((position) => position !== target) ?? target;
          pages.set(target, pages.get(other) ?? new ArrayBuffer(0));
          break;
        }
        default:
          pages.delete(target);
      }
      const read: ArenaRead = async (ranges) =>
        new Map(
          [...pages].filter(([position]) =>
            ranges.some(([first, last]) => position >= first && position <= last),
          ),
        );
      await expect(Arena.records(base.directory, read), `round ${round}`).rejects.toThrow(Finding);
    }
    const directory = Arena.directory(base.directory);
    directory[5] = (directory[5] ?? 0) ^ 1;
    expect(() => Arena.leaves(directory.slice().buffer, base.root)).toThrow(Finding);
  });
});
