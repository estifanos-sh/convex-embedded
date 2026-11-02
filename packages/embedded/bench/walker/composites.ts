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
import { Values } from "../../src/sequence/values";
import { OrderPage } from "../../src/sequence/v2/order";
import { ViewPage } from "../../src/sequence/v2/view";
import { type HeadReads, Kinds3 } from "./composite";
import type { Spent } from "./deployment";
import { named } from "./kinds";
import type { Window } from "../../../../docs/spec/fields/base.yaml";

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
