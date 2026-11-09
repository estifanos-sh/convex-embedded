import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { FieldRef } from "../../../docs/spec/fields/lineage.yaml";
import type { Deferred } from "../../../docs/spec/fields/log.yaml";
import type { Stateless } from "../../../docs/spec/sync/pages.yaml";

const seedRows = makeFunctionReference<"mutation">("pulled:seed");
const spent = makeFunctionReference<"query">("controls:spent");
const seedNotes = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const whole = makeFunctionReference<"query">("notes:whole");
const ids = makeFunctionReference<"query">("notes:ids");
const control = makeFunctionReference<"query">("fieldlog:control");

const SIZES = [100, 5000] as const;
const SEED_STEP = 1000;

type Spent = { ranges: number; documents: number; rows: number; lineages: number };

/** {@link FieldRef}, {@link Stateless}, {@link Deferred} */
export class LineageCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "lineage");
    let stage = "insert";
    const guard = setTimeout(
      () => verdict.fail(`the lineage check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const bounded = async <T>(waited: Promise<T>, what: string): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const answer = await Promise.race([
        waited,
        new Promise<undefined>((resolve) => {
          timer = setTimeout(() => {
            failures.push(`${what}: did not settle within ${settleMs} ms`);
            resolve(undefined);
          }, settleMs);
        }),
      ]);
      clearTimeout(timer);
      return answer;
    };

    const refusals = { a: 0, b: 0 };
    const tap = (who: "a" | "b") => ({
      taps: {
        received: (text: string) => {
          refusals[who] += text.split(/capabilityForeign|capabilityMissing/).length - 1;
        },
      },
    });
    const a = new Replica(join(stores, `lineage-${run}-a`, "store.db"), url, tap("a"));
    await a.open(true);
    await bounded(a.idle(), "A idle");
    a.network.cut();
    await bounded(
      a.replication(({ status }) => status !== "online"),
      "A's network down",
    );
    const notes = `${run}-notes`;
    const [minted] = (await a.mutation(seedNotes, { run: notes, count: 1 })) as string[];
    if (minted === undefined) return verdict.fail("A's insert named no note");
    await a.mutation(type, { id: minted, text: "a" });
    a.network.raise();
    await bounded(a.idle(), "A's offline insert settled");
    const listed = (await hosted.query(ids, {
      run: notes,
      paginationOpts: { numItems: 4, cursor: null },
    })) as { page: string[] };
    const id = listed.page[0];
    if (id === undefined) return verdict.fail("the deployment holds no note of A's insert");
    const named = {
      hosted: (await hosted.query(control, { field: Lineage.ref("notes", id, "body") })) !== null,
      lineage:
        (await hosted.query(control, { field: Lineage.ref("notes", minted, "body") })) !== null,
    };
    if (!named.hosted || named.lineage)
      failures.push(`the field's log stands under ${JSON.stringify(named)}`);

    stage = "followed";
    const b = new Replica(join(stores, `lineage-${run}-b`, "store.db"), url, tap("b"));
    await b.open(true);
    const text = (row: unknown): string => String(Object(Object(row).body).text);
    await bounded(
      b.until(whole, { id }, (row) => text(row) === "a"),
      "B shows A's note",
    );
    await b.mutation(type, { id, text: "b" });
    await bounded(b.idle(), "B's keystroke settled");
    await a.mutation(type, { id, text: "c" });
    await bounded(a.idle(), "A's keystroke settled");
    const live = new ConvexClient(url);
    let unwatch = () => {};
    const deployment =
      (await bounded(
        new Promise<string>((resolve) => {
          unwatch = live.onUpdate(whole, { id }, (row) => {
            if (text(row).length === 3) resolve(text(row));
          });
        }),
        "the deployment renders B's deferred keystroke",
      )) ?? text(await hosted.query(whole, { id }));
    unwatch();
    await live.close();
    if (deployment.length !== 3 || !["a", "b", "c"].every((typed) => deployment.includes(typed)))
      failures.push(`the deployment holds ${JSON.stringify(deployment)}, not all three keystrokes`);
    const shown = { a: "", b: "" };
    const read = { a: "", b: "" };
    const converge = async (replica: Replica, who: "a" | "b") => {
      let stop = () => {};
      await bounded(
        new Promise<void>((resolve) => {
          stop = replica.watch(whole, { id }, (row) => {
            shown[who] = text(row);
            if (shown[who] === deployment) resolve();
          });
        }),
        `${who.toUpperCase()} converges`,
      );
      stop();
      read[who] = text(await replica.query(whole, { id }));
    };
    await converge(a, "a");
    await converge(b, "b");
    const largest = SIZES[SIZES.length - 1] ?? 0;
    for (let from = 0; from < largest; from += SEED_STEP)
      await hosted.mutation(seedRows, { run, from, count: SEED_STEP, bytes: 16 });
    const pages: Record<string, { page: Spent | string; plain: Spent }> = {};
    let spentOver: number | undefined;
    for (const count of SIZES) {
      stage = `page ${count}`;
      const request = {
        kind: "open",
        runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
        functionName: "pulled:rows",
        args: { run, paginationOpts: { numItems: count, cursor: null } },
      };
      const plain = (await hosted.query(spent, { run, count })) as Spent;
      let page: Spent | string;
      try {
        page = (await hosted.query(spent, { run, count, request })) as Spent;
      } catch (error) {
        page = String(error).split("\n")[0]?.slice(0, 200) ?? "threw";
      }
      pages[count] = { page, plain };
      if (typeof page === "string") failures.push(`page ${count}: ${page}`);
      else {
        if (page.rows !== count) failures.push(`page ${count}: sent ${page.rows} rows`);
        if (page.ranges - plain.ranges !== (spentOver ??= page.ranges - plain.ranges))
          failures.push(`page ${count}: ${page.ranges} ranges, Convex's run ${plain.ranges}`);
      }
    }

    await a.close();
    await b.close();
    clearTimeout(guard);

    if (refusals.a + refusals.b > 0)
      failures.push(`capability refusals: A ${refusals.a}, B ${refusals.b}`);
    const counts = { pages, named, refusals, deployment, shown, read };
    for (const failure of failures) console.error(`lineage: ${failure}`);
    console.log(`lineage: ${JSON.stringify(counts)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "lineage",
      phase: "once",
      ops: 3,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.lineage.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
