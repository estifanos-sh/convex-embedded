import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import type { Row } from "./verdict";
import { record } from "./runner/json";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import type { Call, OwnWrites } from "../../../docs/spec/queries/watches.yaml";
import type { Held } from "../../../docs/spec/sync/pages.yaml";
import type { Readback } from "../../../docs/spec/runtime/dispatch.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const get = makeFunctionReference<"query">("papers:get");
const outline = makeFunctionReference<"query">("papers:outline");
const paged = makeFunctionReference<"query">("kinds:paged");
const seed = makeFunctionReference<"mutation">("kinds:seed");
const edit = makeFunctionReference<"mutation">("kinds:edit");

/** A page that holds every row of a run, as the notes demo's drill asks for spaces. */
const ALL = { numItems: 200, cursor: null };

/** The blocks the device inserts into each paper. */
const BLOCKS = 40;

/** How the device met the paper's outline before it inserted. */
type Before = "released" | "unwatched" | "unsettled" | "offline";

/**
 * The `stale` product check: {@link Call} and {@link OwnWrites}. One Node device inserts
 * {@link BLOCKS} blocks into each of four papers of the bench's `papers` and calls the paper's
 * outline. Before inserting it watched the outline until it answered `[]` and released the watch
 * (`released`), never watched it (`unwatched`), released it and calls before its inserts settle
 * (`unsettled`), or released it while a watch of the paper holds the paper ({@link Held}) and inserts
 * and calls offline (`offline`). Every call, and every answer a watch opened after the calls hands,
 * must list every block: online a query call answers the deployment's copy or the device's own
 * writes, never the result a released watch retained from before them. Last it inserts a `kinds`
 * row whose tree holds a node into a run whose list a released watch retained empty, its pushes
 * held on the device: a fresh watch of the list must show the row as its first answer, since a
 * tree node's `_id` names no row ({@link Readback}).
 *
 * Each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes
 * `PREFIX.backend.SCALE.stale.json` and exits 1 when red.
 */
export class StaleCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`stale: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `stale-${run}`, "store.db"), url);
    await device.open(true);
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
    await bounded(
      "the device to come online",
      device.idle().then(() => true),
    );

    const answered: Record<Before, number[]> = {
      released: [],
      unwatched: [],
      unsettled: [],
      offline: [],
    };
    const watched: Record<Before, number[]> = {
      released: [],
      unwatched: [],
      unsettled: [],
      offline: [],
    };
    const call = async (before: Before, paper: string, when: string) => {
      const order = await bounded(`the ${when} call`, device.query(outline, { paper }));
      const listed = Array.isArray(order) ? order.length : -1;
      answered[before].push(listed);
      if (listed !== BLOCKS)
        failures.push(`${before}: the ${when} call listed ${listed} of ${BLOCKS} blocks`);
    };
    const inserts = async (paper: string) => {
      let after: string | null = null;
      for (let index = 0; index < BLOCKS; index++)
        after = String(await device.mutation(insert, { paper, after, text: `block ${index}` }));
    };

    for (const before of ["released", "unwatched", "unsettled", "offline"] as const) {
      stage = before;
      const paper = String(await hosted.mutation(create, { run: `${run}-${before}` }));
      if (before === "offline")
        await bounded(
          "the paper's first answer",
          device.hold(get, { paper }, () => true),
        );
      if (before !== "unwatched")
        await bounded(
          "the outline's first answer",
          device.until<string[]>(outline, { paper }, () => true),
        );
      if (before === "offline") {
        device.network.cut();
        await bounded(
          "the network down",
          device.replication(({ status }) => status !== "online").then(() => true),
        );
      }
      await inserts(paper);
      if (before === "unsettled" || before === "offline") await call(before, paper, "first");
      if (before === "offline") device.network.raise();
      await bounded(
        "the inserts to settle",
        device.idle().then(() => true),
      );
      await call(before, paper, "settled");
      await call(before, paper, "second settled");
      const lengths = watched[before];
      await bounded(
        "a fresh watch to list every block",
        new Promise<true>((resolve) => {
          const stop = device.watch<string[]>(outline, { paper }, (order) => {
            lengths.push(order.length);
            if (order.length !== BLOCKS) return;
            stop();
            resolve(true);
          });
        }),
      );
      const short = lengths.filter((length) => length !== BLOCKS);
      if (short.length > 0)
        failures.push(`${before}: a fresh watch answered ${JSON.stringify(lengths)} blocks`);
      await call(before, paper, "after the watch");
    }

    stage = "tree";
    const kinds = `${run}-tree`;
    await bounded(
      "the list's first answer",
      device.until(paged, { run: kinds, paginationOpts: ALL }, () => true),
    );
    await device.tamper("pushes");
    await device.mutation(seed, { run: kinds });
    const grown = await device.mutation(edit, { run: kinds, kind: "tree", params: [0, 1, 0, 0] });
    const nested = record(grown) ? grown.nested : undefined;
    const nodes = record(nested) ? nested.tree : undefined;
    if (!Array.isArray(nodes) || nodes.length === 0)
      failures.push(`tree: the edit planted no node: ${JSON.stringify(grown)}`);
    await device.tampered(1);
    const trees: number[] = [];
    await bounded(
      "a fresh watch to list the row",
      new Promise<true>((resolve) => {
        const stop = device.watch<{ page: unknown[] }>(
          paged,
          { run: kinds, paginationOpts: ALL },
          ({ page }) => {
            trees.push(page.length);
            if (page.length !== 1) return;
            stop();
            resolve(true);
          },
        );
      }),
    );
    if (trees.some((length) => length !== 1))
      failures.push(`tree: a fresh watch answered ${JSON.stringify(trees)} rows`);
    await device.online(false);
    await device.tamper(null);
    await device.online(true);
    await bounded(
      "the tree's writes to settle",
      device.idle().then(() => true),
    );
    await device.close();
    clearTimeout(guard);

    const counts = { blocks: BLOCKS, calls: answered, watches: watched, trees };
    for (const failure of failures) console.error(`stale: ${failure}`);
    console.log(`stale: ${JSON.stringify(counts)}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "stale",
      ops: 4 * BLOCKS,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.stale.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
