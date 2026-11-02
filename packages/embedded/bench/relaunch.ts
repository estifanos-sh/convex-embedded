import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Wire } from "./linear/wire";
import type { Setting } from "./search";
import { Frames } from "./touched";
import type { CatchUp } from "../../../docs/spec/sync/pages.yaml";

const PAGES = [64, 640] as const;
const MARKED = 16;

type Item = { _id: string; n: number };

interface Shape {
  readonly name: string;
  readonly rows: number;
  readonly seeded: number;
  readonly window: FunctionReference<"query">;
  seed(hosted: ConvexHttpClient, run: string, count: number, from: number): Promise<unknown>;
  readonly mark?: (
    hosted: ConvexHttpClient,
    run: string,
    lo: number,
    hi: number,
  ) => Promise<unknown>;
  readonly marked?: (items: Item[]) => boolean;
  edit(device: Replica, run: string, first: Item, k: number): Promise<unknown>;
}

const SHAPES: readonly Shape[] = [
  {
    name: "plain",
    rows: 64,
    seeded: 500,
    window: makeFunctionReference<"query">("watch:window"),
    seed: (hosted, run, count, from) =>
      hosted.mutation(makeFunctionReference<"mutation">("watch:seed"), {
        run,
        count,
        bytes: 40,
        from,
      }),
    edit: (device, run, first, k) =>
      device.mutation(makeFunctionReference<"mutation">("watch:bump"), {
        run,
        n: first.n,
        body: `edit ${k}`,
      }),
  },
  {
    name: "texts",
    rows: 8,
    seeded: 100,
    window: makeFunctionReference<"query">("titles:window"),
    seed: (hosted, run, count, from) =>
      hosted.mutation(makeFunctionReference<"mutation">("titles:seedMany"), {
        run,
        n: count,
        title: "A title of a held page",
        from,
      }),
    mark: (hosted, run, lo, hi) =>
      hosted.mutation(makeFunctionReference<"mutation">("titles:mark"), {
        run,
        lo,
        hi,
        every: 8,
        title: "A title moved once",
      }),
    marked: (items) => items.some((item) => "title" in item && item.title === "A title moved once"),
    edit: (device, _run, first, k) =>
      device.mutation(makeFunctionReference<"mutation">("titles:edit"), {
        id: first._id,
        pos: 0,
        remove: 0,
        text: `${k}`,
      }),
  },
];

/** The `relaunch` check ({@link CatchUp}); `bench/SPEC.md` names what it counts. */
export class RelaunchCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`relaunch: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const landed = await Promise.race([waited, late]);
      clearTimeout(timer);
      if (landed === undefined) failures.push(`${stage}: ${what} within ${settleMs} ms`);
      return landed;
    };
    const launches: {
      shape: string;
      pages: number;
      added: Record<string, number>;
      rowsMs: number;
      settleMs: number | undefined;
      received: number;
    }[] = [];
    const windows: Record<string, [number, number]> = {};
    for (const shape of SHAPES) {
      for (const pages of PAGES) {
        const list = `${run}:${shape.name}:${pages}`;
        const total = pages * shape.rows;
        const page = (k: number): Record<string, Value> => ({
          run: list,
          lo: k * shape.rows,
          hi: (k + 1) * shape.rows,
        });
        stage = `seed ${shape.name} ${pages}`;
        for (let from = 0; from < total; from += shape.seeded)
          await shape.seed(hosted, list, Math.min(shape.seeded, total - from), from);
        const path = join(stores, `relaunch-${run}`, `${shape.name}-${pages}.db`);

        stage = `hold ${shape.name} ${pages}`;
        const holder = new Replica(path, url);
        await holder.open(true);
        for (let k = 0; k < pages; k += 1) holder.watch(shape.window, page(k), () => {});
        await bounded(
          "every page to answer",
          Promise.all(
            Array.from({ length: pages }, (_, k) =>
              holder.until<Item[]>(shape.window, page(k), (items) => items.length === shape.rows),
            ),
          ),
        );
        const { mark, marked } = shape;
        if (mark !== undefined && marked !== undefined) {
          for (let lo = 0; lo < total; lo += MARKED * shape.rows)
            await mark(hosted, list, lo, Math.min(total, lo + MARKED * shape.rows));
          await bounded(
            "every page to show its moved row",
            Promise.all(
              Array.from({ length: pages }, (_, k) =>
                holder.until<Item[]>(shape.window, page(k), marked),
              ),
            ),
          );
        }
        await bounded(
          "the holder to read idle",
          holder.idle().then(() => true),
        );
        await holder.close();

        stage = `launch ${shape.name} ${pages}`;
        const wire = new Wire();
        const frames = new Frames();
        const device = new Replica(path, url, {
          taps: {
            sent: (text) => {
              wire.taps.sent(text);
              frames.sent(text);
            },
            received: (text) => {
              wire.taps.received(text);
              frames.received(text);
            },
          },
        });
        const from = Date.now() / 1000;
        const launched = performance.now();
        await device.open(true);
        device.watch(shape.window, page(0), () => {});
        const shown = await bounded(
          "the opened page to show its rows",
          device.until<Item[]>(shape.window, page(0), (items) => items.length === shape.rows),
        );
        const rowsMs = performance.now() - launched;
        let settled: number | undefined;
        const first = shown?.[0];
        if (first === undefined) failures.push(`${stage}: the opened page shows no row`);
        else {
          const before = device.settled.length;
          const editing = performance.now();
          await shape.edit(device, list, first, pages);
          const landed = await bounded(
            "the edit to settle",
            device.holding(device.settled, before + 1).then(() => true),
          );
          if (landed !== undefined) settled = performance.now() - editing;
        }
        await bounded(
          "the device to read idle",
          device.idle().then(() => true),
        );
        await bounded("every query the launch added to answer", frames.quiet());
        windows[`${shape.name} ${pages} launch`] = [from, Date.now() / 1000];
        const added = frames.take();
        delete added.identity;
        launches.push({
          shape: shape.name,
          pages,
          added,
          rowsMs,
          settleMs: settled,
          received: wire.received,
        });
        await device.destroy();
      }
    }
    clearTimeout(guard);
    const gates = SHAPES.map((shape) => {
      const [n, m] = PAGES;
      const of = (pages: number) =>
        launches.find((launch) => launch.shape === shape.name && launch.pages === pages);
      const queries = (launch: ReturnType<typeof of>) =>
        Object.values(launch?.added ?? {}).reduce((sum, count) => sum + count, 0);
      const small = of(n);
      const large = of(m);
      const gate = {
        gate: `relaunch ${shape.name}: queries a launch adds opening one of the queries its store holds`,
        unit: "queries per launch",
        n,
        m,
        at: queries(small),
        atM: queries(large),
        bound: "at M <= at N",
        pass: small !== undefined && large !== undefined && queries(large) <= queries(small),
      };
      if (!gate.pass)
        failures.push(
          `${shape.name}: a launch added ${gate.atM} queries holding ${m} pages against ${gate.at} holding ${n}`,
        );
      return gate;
    });
    for (const failure of failures) console.error(`relaunch: ${failure}`);
    for (const gate of gates) console.log(`gate ${JSON.stringify(gate)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "relaunch",
      phase: "once",
      ops: launches.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const result = {
      browser: "node",
      rows: [row],
      scale,
      launches,
      windows,
      gates,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.relaunch.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(result, null, 2));
    }
    console.log(JSON.stringify(launches));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
