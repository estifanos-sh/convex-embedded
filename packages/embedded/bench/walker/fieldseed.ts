import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { canonicalJson } from "../../src/lib/hash";
import { Kinds } from "../../src/server/kinds";
import type { Kind } from "../../src/sequence/schema";
import schema from "../linear/convex/schema";
import { Author, FieldLog } from "./fieldlog";
import type { Listed, Stamped } from "../../../../docs/spec/fields/log.yaml";

const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");
const grow = makeFunctionReference<"mutation">("kinds:grow");

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

const nested = (): Kind => {
  const field = schema.analysis.storeSchema.tables
    .find(({ name }) => name === "kinds")
    ?.mergeFields?.find(({ field }) => field === "nested");
  if (field === undefined) throw new Error("no field nested");
  return Kinds.of(field);
};

const PUSH = "embedded:push";
const SETTLE = "_embedded/transport/_settle:run";
const LAST = 8;
const LINEAR = 1.5;
const SPIN = 120_000_000;

interface Cost {
  readonly documents: number;
  readonly bytes: number;
}

/** {@link Listed} */
export class FieldSeed {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const seed = new FieldSeed(gate);
    return [
      ["seedpin silent: a device silent past 10 and 100 rewrites", () => seed.silent()],
      ["seedpin racing: a device racing hosted appends", () => seed.racing()],
      ["seedpin sink: two settles inside a deferred row's push", () => seed.sink()],
    ];
  }

  async #list(label: string): Promise<{ id: string; run: string; make: () => Promise<Author> }> {
    const { gate } = this;
    const run = `${label}-${Date.now()}`;
    const id = String(await gate.hosted.mutation(seedKinds, { run }));
    await gate.idle();
    return {
      id,
      run,
      make: async () => {
        const author = new Author(gate, id, undefined, "kinds", "nested", nested());
        await author.catchUp();
        return author;
      },
    };
  }

  static #grown(author: Author, n: number): Value {
    const held = author.fold.value(undefined) as { list?: Value[] } | undefined;
    return { ...held, list: [...(held?.list ?? []), { n, v: n % 250 }] };
  }

  async #agreed(label: string, id: string, authors: readonly Author[], want: readonly number[]) {
    const { gate } = this;
    await gate.idle();
    for (const author of authors) await author.catchUp();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const row = canonicalJson(held?.nested);
    for (const [at, author] of authors.entries())
      gate.check(
        canonicalJson(author.fold.value(undefined)) === row,
        `${label}: author ${at} differs from the row`,
      );
    const { list = [] } = (held?.nested ?? {}) as { list?: { n: number }[] };
    const shown = new Set(list.map(({ n }) => n));
    for (const n of want) gate.check(shown.has(n), `${label}: item ${n} is gone`);
    print(`  ${label}: agreed on ${list.length} items`);
  }

  async #lastRewrites(writes: number): Promise<{ push: Cost; settle: Cost }> {
    const { gate } = this;
    const label = `silent ${writes}`;
    const { id, make } = await this.#list(label);
    const silent = await make();
    const writer = await make();
    await silent.send([silent.put(FieldSeed.#grown(silent, 1))]);
    await gate.idle();
    await writer.catchUp();
    const write = async (n: number): Promise<void> => {
      const [answer] = await writer.send([writer.put(FieldSeed.#grown(writer, n))]);
      gate.check(answer?.outcome === "merge", `${label}: write ${n} answered ${answer?.outcome}`);
      await gate.idle();
      await writer.catchUp();
    };
    for (let n = 10; n < 10 + writes - LAST; n += 1) await write(n);
    const spent = await gate.spent(async () => {
      for (let n = 10 + writes - LAST; n < 10 + writes; n += 1) await write(n);
    });
    const pushed = spent.get(PUSH);
    const settled = spent.get(SETTLE);
    const [back] = await silent.send([silent.put(FieldSeed.#grown(silent, 2))]);
    print(`  ${label}: the silent device returns: ${back?.outcome}`);
    gate.check(back?.outcome === "merge", `${label}: its return answered ${back?.outcome}`);
    await this.#agreed(label, id, [silent, writer], [1, 2, 10 + writes - 1]);
    const cost = (held: typeof pushed, per: number): Cost => ({
      documents: (held?.documents ?? 0) / per,
      bytes: (held?.bytes ?? 0) / per,
    });
    return { push: cost(pushed, LAST), settle: cost(settled, LAST) };
  }

  async silent(): Promise<void> {
    const [small, large] = [await this.#lastRewrites(10), await this.#lastRewrites(100)];
    print(
      `  a live write's push ${small.push.documents}, then ${large.push.documents} documents; ` +
        `${small.push.bytes}, then ${large.push.bytes} bytes`,
    );
    print(
      `  its settles ${small.settle.documents}, then ${large.settle.documents} documents; ` +
        `${small.settle.bytes}, then ${large.settle.bytes} bytes`,
    );
    const docs = large.settle.documents / small.settle.documents;
    this.gate.check(docs <= LINEAR, `silent: a settle reads ${docs.toFixed(2)}x at 100 rewrites`);
  }

  async #race(hosted: number): Promise<Cost & { calls: number }> {
    const { gate } = this;
    const label = `racing ${hosted}`;
    const { id, run, make } = await this.#list(label);
    const device = await make();
    await device.send([device.put(FieldSeed.#grown(device, 100_000))]);
    await gate.idle();
    for (let at = 0; at < hosted; at += 1) await gate.hosted.mutation(grow, { run, count: 1 });
    await gate.idle();
    await device.catchUp();
    const want = [100_000];
    const spent = await gate.spent(async () => {
      for (let at = 1; at <= LAST; at += 1) {
        for (const _ of [0, 1, 2]) {
          await gate.hosted.mutation(grow, { run, count: 1 });
          await gate.idle();
        }
        const n = 100_000 + at;
        want.push(n);
        const [answer] = await device.send([device.put(FieldSeed.#grown(device, n))]);
        gate.check(answer?.outcome === "merge", `${label}: push ${at} answered ${answer?.outcome}`);
        await gate.idle();
        await device.catchUp();
      }
    });
    await this.#agreed(label, id, [device], want);
    const pushed = spent.get(PUSH);
    return {
      documents: (pushed?.documents ?? 0) / LAST,
      bytes: (pushed?.bytes ?? 0) / LAST,
      calls: pushed?.runs ?? 0,
    };
  }

  /** {@link Stamped} */
  async sink(): Promise<void> {
    const { gate } = this;
    const { id, run, make } = await this.#list("sink");
    const device = await make();
    await device.send([device.put(FieldSeed.#grown(device, 100_000))]);
    await gate.idle();
    await gate.hosted.mutation(grow, { run, count: 1 });
    await gate.idle();
    await device.catchUp();
    const written = FieldSeed.#grown(device, 100_001);
    const record = device.record(
      "kinds:held",
      () => ({ id, field: "nested", value: written, spin: SPIN }),
      (frontier, counter, clock) =>
        device.fold.write(frontier, [device.writer, counter], [device.writer, clock], written),
      written,
    );
    let answer: { outcome?: string } | undefined;
    const spent = await gate.spent(async () => {
      const pushing = device.send([record]);
      await new Promise((started) => setTimeout(started, 60));
      for (const _ of [0, 1, 2]) {
        await gate.hosted.mutation(grow, { run, count: 1 }, { skipQueue: true });
        await gate.idle();
      }
      [answer] = await pushing;
    });
    const pushed = spent.get(PUSH);
    print(
      `  the push answered ${answer?.outcome}: ${pushed?.runs} runs, ${pushed?.occ} conflicts on ${[...(pushed?.conflicted ?? [])].join(",")}, ${pushed?.seconds?.toFixed(2)} s`,
    );
    gate.check(answer?.outcome === "merge", `sink: the push answered ${answer?.outcome}`);
    gate.check(device.flipped.size === 0, "sink: the row was flipped");
    const [next] = await device.send([device.put(FieldSeed.#grown(device, 100_002))]);
    gate.check(next?.outcome === "merge", `sink: the next record answered ${next?.outcome}`);
    await this.#agreed("sink", id, [device], [100_000, 100_001, 100_002]);
  }

  async racing(): Promise<void> {
    const [small, large] = [await this.#race(100), await this.#race(1000)];
    print(
      `  a racing push ${small.documents}, then ${large.documents} documents; ` +
        `${small.bytes}, then ${large.bytes} bytes; ${small.calls}, then ${large.calls} runs`,
    );
    const docs = large.documents / small.documents;
    this.gate.check(docs <= LINEAR, `racing: a push reads ${docs.toFixed(2)}x at 10N`);
  }
}
