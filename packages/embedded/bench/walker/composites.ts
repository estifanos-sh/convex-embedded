/**
 * What a field of another kind costs the deployment at its size (the quadratics audit's C1): a
 * list of `size` maps seeded a record at a time by one device, then one write of one item's plain
 * value, over the in-memory deployment (`deployment.ts`). The batch that places it reads and
 * decodes the pages its change touches and renders the change, never the field; a `B` reads the
 * pages its value renders, never an order page its steps do not reach, so a list typed at
 * scattered places reads none of its order; and the compile reads what its resolve steps into.
 */
import type { Value } from "convex/values";

import { LIMITS } from "../../src/lib/limits";
import { Diff } from "../../src/sequence/diff";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { OrderPage } from "../../src/sequence/v2/order";
import { ViewPage } from "../../src/sequence/v2/view";
import { type Handed, type HeadReads, Kinds3 } from "./composite";
import type { Spent } from "./deployment";
import { named } from "./kinds";
import type { Window } from "../../../../docs/spec/fields/base.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";

/** What one write's batch, `B` and compile spent. */
export interface Cost {
  /** Documents the batch placing it read. */
  readonly batch: number;
  /** Order and view pages the batch decoded. */
  readonly decoded: number;
  /** JSON the batch rendered, in UTF-16 units. */
  readonly rendered: number;
  /** Documents the write's `B` read, and of them order pages. */
  readonly read: number;
  readonly orders: number;
  /** Documents the compile read past its `B`. */
  readonly compile: number;
}

const items = (value: Value): Value[] => (Array.isArray(value) ? value : []);

export class CompositeCost {
  static #decoded = 0;
  static #rendered = 0;

  /** Run `work` counting the pages it decodes and the JSON it renders. */
  static async #counted<T>(work: () => Promise<T>): Promise<T> {
    const view = ViewPage.decode.bind(ViewPage);
    const order = OrderPage.decode.bind(OrderPage);
    const stringify = JSON.stringify;
    ViewPage.decode = (bytes) => {
      CompositeCost.#decoded += 1;
      return view(bytes);
    };
    OrderPage.decode = (bytes) => {
      CompositeCost.#decoded += 1;
      return order(bytes);
    };
    JSON.stringify = new Proxy(stringify, {
      apply(target, self, args) {
        const out: unknown = Reflect.apply(target, self, args);
        if (typeof out === "string") CompositeCost.#rendered += out.length;
        return out;
      },
    });
    try {
      return await work();
    } finally {
      ViewPage.decode = view;
      OrderPage.decode = order;
      JSON.stringify = stringify;
    }
  }

  /**
   * Seed a list of `size` maps, `chunk` items a record, each record's items placed by `place`
   * among the ones before; then write one item's plain value and count its batch, `B` and compile.
   */
  static async run(size: number, scattered: boolean): Promise<Cost> {
    const simulation = await CompositeCost.#seed(size, scattered);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    CompositeCost.#edit(simulation);
    if (device.inflight.length === from) throw new Error("the write authored nothing");
    const base = await simulation.base(0, from);
    const push = await simulation.push(0, from);
    CompositeCost.#decoded = 0;
    CompositeCost.#rendered = 0;
    const { batches } = await CompositeCost.#counted(() => CompositeCost.#settle(simulation, true));
    await simulation.head();
    return {
      batch: batches.reduce((sum, spent) => sum + spent.documentsRead, 0),
      decoded: CompositeCost.#decoded,
      rendered: CompositeCost.#rendered,
      read: base.documentsRead,
      orders: base.tables.get("orderPages")?.docs ?? 0,
      compile: push.documentsRead - base.documentsRead,
    };
  }

  /**
   * The same list, one item's value written, compiled as a Head: the pages `Compile.of` reads
   * against the first compile's alone and against two separate compiles, and how many of its
   * outputs differ from the separate compiles' bytes (`Kinds3.headReads`).
   */
  static async head(size: number): Promise<HeadReads> {
    const simulation = await CompositeCost.#seed(size, true);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    simulation.write(0, (value) => {
      const held = items(value);
      const middle = Math.floor(held.length / 2);
      return [...held.slice(0, middle), { n: 7, v: 7 }, ...held.slice(middle + 1)];
    });
    if (device.inflight.length === from) throw new Error("the write authored nothing");
    return await simulation.headReads(0, from);
  }

  /**
   * A list of `size` maps, then a read-ahead segment of records each appending one item, read as one
   * segment: the bytes a linked record's `B` answers, on average past the segment's first.
   */
  static async chain(size: number): Promise<number> {
    const simulation = await CompositeCost.#seed(size, false);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    for (let at = 0; at < LIMITS.sequencerBatch; at++)
      simulation.write(0, (value) => [...items(value), { n: 1, v: at }]);
    const [, ...links] = await simulation.chain(0, from);
    return Math.round(links.reduce((sum, bytes) => sum + bytes, 0) / Math.max(links.length, 1));
  }

  /** Linked records over integer-keyed maps holding ids, rebuilt wrongly ({@link Shared}). */
  static async keyed(rounds: number): Promise<number> {
    const kind = named("list");
    if (kind === undefined) throw new Error("no list kind");
    const simulation = new Kinds3("list", kind, 1);
    await simulation.start();
    simulation.write(0, () =>
      Array.from({ length: 8 }, (_, at) => ({ n: 0, b: `id:b${at}`, "9": `id:9${at}`, "10": "x" })),
    );
    await CompositeCost.#settle(simulation, false);
    let wrong = 0;
    for (let round = 0; round < rounds; round++) {
      for (const key of ["10", "9", "b", "10", "n", "9"])
        simulation.write(0, (value) =>
          items(value).map((item, at) => {
            const fields = Values.object(item) ?? {};
            if (at !== round % 8) return item;
            return key === "n"
              ? { ...fields, n: Number(fields.n) + 1 }
              : { ...fields, [key]: `id:${key}${round}` };
          }),
        );
      wrong += await simulation.mismatched(0, 0);
      await CompositeCost.#settle(simulation, false);
    }
    return wrong;
  }

  /** {@link Shared} */
  static async handed(size: number): Promise<Handed> {
    const simulation = await CompositeCost.#ids(size);
    const id = (at: number): string => `paragraphs|${at.toString(16).padStart(36, "0")}`;
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    for (let at = 0; at < LIMITS.sequencerBatch; at++)
      simulation.write(0, (value) => [...items(value), id(size + at)]);
    const [, ...links] = await simulation.handed(0, from);
    const mean = (of: (handed: Handed) => number): number =>
      Math.round(links.reduce((sum, handed) => sum + of(handed), 0) / Math.max(links.length, 1));
    return {
      hosted: mean(({ hosted }) => hosted),
      bytes: mean(({ bytes }) => bytes),
      frame: mean(({ frame }) => frame),
      json: mean(({ json }) => json),
    };
  }

  /** The mean bytes a linked record's run hands `enqueue`: 32 appends on a cursor of 32 more. */
  static async enqueued(size: number): Promise<number> {
    const simulation = await CompositeCost.#ids(size);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    const id = (at: number): string => `paragraphs|${at.toString(16).padStart(36, "0")}`;
    for (let at = 0; at < 2 * LIMITS.sequencerBatch; at++)
      simulation.write(0, (value) => [...items(value), id(size + at)]);
    await simulation.push(0, from, from + LIMITS.sequencerBatch);
    const [, ...links] = await simulation.enqueued(0, from, from + LIMITS.sequencerBatch);
    return Math.round(links.reduce((sum, bytes) => sum + bytes, 0) / Math.max(links.length, 1));
  }

  /** The pages a compile reads of its `B` on a list of `size` ids, per record of 32 appends on a cursor of 32 more ({@link Window}). */
  static async compiled(size: number): Promise<number> {
    const simulation = await CompositeCost.#ids(size);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    const id = (at: number): string => `paragraphs|${at.toString(16).padStart(36, "0")}`;
    for (let at = 0; at < 2 * LIMITS.sequencerBatch; at++)
      simulation.write(0, (value) => [...items(value), id(size + at)]);
    await simulation.push(0, from, from + LIMITS.sequencerBatch);
    const spent = await simulation.compiles(0, from, from + LIMITS.sequencerBatch);
    return spent.reduce((sum, each) => sum + each.documentsRead, 0) / Math.max(spent.length, 1);
  }

  /** The bytes an append's push hands its compile ({@link Window}). */
  static async crossed(size: number): Promise<number> {
    const simulation = await CompositeCost.#seed(size, false);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    simulation.write(0, (value) => [...items(value), { n: 1, v: 1 }]);
    simulation.crossed = 0;
    await simulation.push(0, from);
    return simulation.crossed;
  }

  /** The records of each kind whose windowed compile differs from the whole law's ({@link Window}). */
  static async windowed(rounds: number): Promise<number> {
    let wrong = 0;
    for (const name of ["list", "ids", "tree", "map", "set", "optional", "doc", "count", "cell"]) {
      const kind = named(name);
      if (kind === undefined) throw new Error(`no ${name} kind`);
      const simulation = new Kinds3(name, kind, 2);
      simulation.check = true;
      simulation.diverge = 3;
      await simulation.start();
      let state = 7;
      const next = (): number => (state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0);
      for (let round = 0; round < rounds; round++) {
        for (let at = 0; at < 6; at++) {
          const w = next() % 2;
          simulation.author(w, [next() % 1_000, next() % 1_000, next() % 100_000, next() % 1_000]);
        }
        for (const w of [0, 1]) {
          await simulation.push(w, 0);
          await simulation.sequence();
          simulation.learn(0);
          simulation.learn(1);
          await simulation.pins();
        }
      }
      wrong += simulation.unequal;
    }
    return wrong;
  }

  /** Writes at a window's edges, compiled windowed and whole, that differ or are refused unexpectedly ({@link Window}). */
  static async edges(size: number): Promise<number> {
    const same = (base: Value): Value[] => [...items(base)];
    const copy = (base: Value, at: number): Value => {
      const held = Values.object(same(base).at(at));
      return held === undefined ? null : { ...held };
    };
    const nan = new Float64Array(new BigUint64Array([0x7ff8_0000_0000_0001n]).buffer)[0] ?? NaN;
    const bytes = (at: number): ArrayBuffer => Uint8Array.of(at % 3, 0xff).buffer;
    const seeds: Record<string, (at: number) => Value> = {
      "zeroes negated": (at) => at % 3,
      "NaN moved": (at) => (at % 3 === 0 ? NaN : at % 3),
      "NaN of other bits": (at) => (at % 3 === 0 ? NaN : at % 3),
      "lone surrogate for its replacement": (at) => ["\uFFFD", "\uD800", "k"][at % 3] ?? null,
      "lone surrogate inside an object": (at) => ({ s: at % 3 === 0 ? "\uFFFD" : `k${at % 3}` }),
      "bytes moved": bytes,
      "bytes changed": bytes,
    };
    const ids: [string, (base: Value) => Value][] = [
      ["copied", (base) => [...same(base), ...same(base)]],
      ["reversed then kept", (base) => [...same(base).reverse(), ...same(base)]],
      [
        "duplicate inside",
        (base) => {
          const out = same(base);
          return [...out.slice(0, 2), out[1] ?? null, ...out.slice(2)];
        },
      ],
      [
        "duplicate at the end",
        (base) => {
          const out = same(base);
          return [...out, out.at(-1) ?? null];
        },
      ],
      ["first to last", (base) => [...same(base).slice(1), same(base)[0] ?? null]],
      ["last to first", (base) => [same(base).at(-1) ?? null, ...same(base).slice(0, -1)]],
      ["emptied", () => []],
      ["zeroes negated", (base) => same(base).map((value) => (value === 0 ? -0 : value))],
      ["NaN moved", (base) => [...same(base).slice(1), same(base)[0] ?? null]],
      [
        "NaN of other bits",
        (base) => same(base).map((value) => (Number.isNaN(value) ? nan : value)),
      ],
      [
        "lone surrogate for its replacement",
        (base) => same(base).map((value) => (value === "\uFFFD" ? "\uD800" : value)),
      ],
      [
        "lone surrogate inside an object",
        (base) =>
          same(base).map((value) =>
            Values.get(value, "s") === "\uFFFD" ? { s: "\uD800" } : value,
          ),
      ],
      ["bytes moved", (base) => [same(base).at(-1) ?? null, ...same(base).slice(0, -1)]],
      [
        "bytes changed",
        (base) => same(base).map((value, at) => (at === 1 ? Uint8Array.of(9).buffer : value)),
      ],
    ];
    const lists: [string, (base: Value) => Value, boolean][] = [
      ["first to last", (base) => [...same(base).slice(1), same(base)[0] ?? null], false],
      ["last to first", (base) => [same(base).at(-1) ?? null, ...same(base).slice(0, -1)], false],
      ["reversed", (base) => same(base).reverse(), false],
      ["emptied", () => [], false],
      [
        "ends changed",
        (base) =>
          same(base).map((item, at, all) =>
            at === 0 || at === all.length - 1 ? { ...Values.object(item), n: 9 } : item,
          ),
        false,
      ],
      [
        "an id of the prefix again",
        (base) => [same(base)[0] ?? null, copy(base, 0), ...same(base).slice(1)],
        true,
      ],
      ["an id of the suffix again", (base) => [copy(base, -1), ...same(base)], true],
      ["an id twice at the end", (base) => [...same(base), copy(base, 2)], true],
      ["an id the field lacks", (base) => [...same(base), { _id: "k57zzzz", n: 1, v: 1 }], true],
    ];
    let wrong = 0;
    for (const [name, make] of ids) {
      const seed = seeds[name] ?? ((at: number) => `k${at % 3}`);
      wrong += await CompositeCost.#edge(
        "ids",
        Array.from({ length: size }, (_, at) => seed(at)),
        make,
        false,
      );
    }
    for (const [, make, refused] of lists)
      wrong += await CompositeCost.#edge(
        "list",
        Array.from({ length: size }, (_, at) => ({ n: 0, v: at })),
        make,
        refused,
      );
    return wrong;
  }

  static async #edge(
    name: string,
    seed: readonly Value[],
    make: (base: Value) => Value,
    refused: boolean,
  ): Promise<number> {
    const kind = named(name);
    if (kind === undefined) throw new Error(`no ${name} kind`);
    const simulation = new Kinds3(name, kind, 1);
    await simulation.start();
    simulation.write(0, () => [...seed]);
    await CompositeCost.#settle(simulation, false);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    simulation.write(0, (value) => [...items(value), seed[0] ?? null]);
    if (device.inflight.length === from) throw new Error("the write authored nothing");
    simulation.check = true;
    simulation.tamper = make;
    await simulation.push(0, from);
    return simulation.unequal > 0 || simulation.outcomes.rejected !== (refused ? 1 : 0) ? 1 : 0;
  }

  /** The runs of the write law one compile of a list's append makes beside a set of `members`. */
  static async laws(members: number): Promise<number> {
    const kind: Kind = {
      kind: "map",
      fields: [
        ["meta", { kind: "set" }],
        ["ids", { kind: "list", item: { kind: "value" } }],
      ],
    };
    const simulation = new Kinds3("laws", kind, 1);
    await simulation.start();
    const held = (value: Value): { meta: Value[]; ids: Value[] } => ({
      meta: items(Values.object(value)?.["meta"] ?? []),
      ids: items(Values.object(value)?.["ids"] ?? []),
    });
    for (let from = 0; from < members; from += 200) {
      simulation.write(0, (value) => {
        const { meta, ids } = held(value);
        const added = Array.from({ length: Math.min(200, members - from) }, (_, at) => from + at);
        return { meta: [...meta, ...added], ids };
      });
      await CompositeCost.#settle(simulation, false);
    }
    simulation.write(0, (value) => ({ ...held(value), ids: ["a", "b", "c"] }));
    await CompositeCost.#settle(simulation, false);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    simulation.write(0, (value) => {
      const { meta, ids } = held(value);
      return { meta, ids: [...ids, "d"] };
    });
    if (device.inflight.length === from) throw new Error("the write authored nothing");
    const edits = Diff.edits.bind(Diff);
    const law = Diff.edits;
    let runs = 0;
    Diff.edits = (...args) => {
      runs += 1;
      return edits(...args);
    };
    try {
      await simulation.push(0, from);
    } finally {
      Diff.edits = law;
    }
    return runs;
  }

  /** The write law's runs in a windowed compile of an append to an item's plain list of `size` ({@link Window}). */
  static async nested(size: number): Promise<number> {
    const kind: Kind = {
      kind: "list",
      item: { kind: "map", fields: [["tags", { kind: "list", item: { kind: "value" } }]] },
    };
    const simulation = new Kinds3("nested", kind, 1);
    await simulation.start();
    const tagged = (value: Value, added: readonly Value[]): Value[] => {
      const item = Values.object(items(value)[0]) ?? {};
      return [{ ...item, tags: [...items(item["tags"] ?? []), ...added] }];
    };
    simulation.write(0, (value) =>
      tagged(
        value,
        Array.from({ length: size }, (_, at) => `t${at}`),
      ),
    );
    await CompositeCost.#settle(simulation, false);
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    const from = device.inflight.length;
    simulation.write(0, (value) => tagged(value, ["last"]));
    if (device.inflight.length === from) throw new Error("the write authored nothing");
    const edits = Diff.edits.bind(Diff);
    const law = Diff.edits;
    let runs = 0;
    Diff.edits = (...args) => {
      runs += 1;
      return edits(...args);
    };
    try {
      await simulation.push(0, from);
    } finally {
      Diff.edits = law;
    }
    return runs;
  }

  /** The records of each kind, read ahead as segments, that a link rebuilds into another `B`. */
  static async linked(rounds: number): Promise<number> {
    let wrong = 0;
    for (const name of ["list", "tree", "map", "set", "optional", "doc"]) {
      const kind = named(name);
      if (kind === undefined) throw new Error(`no ${name} kind`);
      const simulation = new Kinds3(name, kind, 2);
      await simulation.start();
      let state = 1;
      const next = (): number => (state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0);
      const params = (): [number, number, number, number] => [
        next() % 1_000,
        next() % 1_000,
        next() % 100_000,
        next() % 1_000,
      ];
      const settle = async (w: number): Promise<void> => {
        await simulation.push(w, 0);
        await simulation.sequence();
        simulation.learn(0);
        simulation.learn(1);
        await simulation.pins();
      };
      for (let at = 0; at < 4; at++) {
        simulation.author(0, params());
        await settle(0);
      }
      for (let round = 0; round < rounds; round++) {
        for (let at = 0; at < 6; at++) {
          simulation.author(0, params());
          if (next() % 5 < 2) {
            simulation.author(1, params());
            await settle(1);
          }
        }
        wrong += await simulation.mismatched(0, 0);
        await settle(0);
      }
    }
    return wrong;
  }

  /** One item of the middle of the list written a new plain value. */
  static #edit(simulation: Kinds3): void {
    simulation.write(0, (value) => {
      const held = items(value);
      const middle = Math.floor(held.length / 2);
      return held.map((item, at) =>
        at === middle ? { ...Values.object(item), v: 1000 + Number(Values.object(item)?.v) } : item,
      );
    });
  }

  static async #seed(size: number, scattered: boolean): Promise<Kinds3> {
    const kind = named("list");
    if (kind === undefined) throw new Error("no list kind");
    const simulation = new Kinds3("list", kind, 1);
    await simulation.start();
    const chunk = scattered ? 32 : 64;
    for (let from = 0; from < size; from += chunk) {
      const added = Array.from({ length: Math.min(chunk, size - from) }, (_, at) => ({
        n: 0,
        v: (from + at) % 100,
      }));
      simulation.write(0, (value) => {
        const held = items(value);
        if (!scattered) return [...held, ...added];
        const out = [...held];
        for (let at = added.length - 1; at >= 0; at--)
          out.splice(
            Math.floor(((at + 1) * held.length) / (added.length + 1)),
            0,
            added[at] ?? null,
          );
        return out;
      });
      await CompositeCost.#settle(simulation, false);
    }
    return simulation;
  }

  /** A list of `size` minted ids, appended and placed 64 at a time. */
  static async #ids(size: number): Promise<Kinds3> {
    const kind = named("ids");
    if (kind === undefined) throw new Error("no ids kind");
    const simulation = new Kinds3("ids", kind, 1);
    await simulation.start();
    const id = (at: number): string => `paragraphs|${at.toString(16).padStart(36, "0")}`;
    for (let from = 0; from < size; from += 64) {
      const added = Array.from({ length: Math.min(64, size - from) }, (_, at) => id(from + at));
      simulation.write(0, (value) => [...items(value), ...added]);
      await CompositeCost.#settle(simulation, false);
    }
    return simulation;
  }

  static async #settle(
    simulation: Kinds3,
    pushed: boolean,
  ): Promise<{ readonly batches: Spent[]; readonly collects: Spent[] }> {
    if (!pushed) await simulation.push(0, 0);
    const spent = await simulation.sequence();
    simulation.learn(0);
    await simulation.pins();
    return spent;
  }
}
