import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Manifest } from "../../../docs/spec/fields/disclosure.yaml";
import type { Unheld } from "../../../docs/spec/mutations/online.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const page = makeFunctionReference<"query">("papers:page");

type Block = { _id: string; content?: { text: string } };

/**
 * The `copied` product check: {@link Manifest} for a page the deployment answers online. Two Node
 * devices watch one paper's page of blocks: the deployment inserts blocks and types into them,
 * one device inserts and types its own, and the other types into all of them; the deployment then
 * inserts empty blocks that it and the second device type into at once, the device before its page
 * lands them and its socket dropped once meanwhile, and both devices reconnect three times while
 * the two type on. Every answer either
 * watch hands back holds each block whole: a block's required collaborative field is never missing
 * from a row, the deployment's copy loading while the device holds no state of it. Every
 * keystroke is typed with the network up, so the deployment decides one naming a block the device
 * has not landed, never the device ({@link Unheld}); any other refusal is counted with its message.
 * It writes `PREFIX.backend.SCALE.copied.json` and exits 1 when red.
 */
export class CopiedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    let stage = "open";
    const failures: string[] = [];
    const guard = setTimeout(() => {
      console.error(`copied: stalled past its guard at ${stage}: ${JSON.stringify(failures)}`);
      process.exit(1);
    }, guardMs);
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const a = new Replica(join(stores, `copied-${run}`, "a.db"), url);
    const b = new Replica(join(stores, `copied-${run}`, "b.db"), url);
    await Promise.all([a.open(true), b.open(true)]);
    await Promise.all([a.idle(), b.idle()]);
    const paper = String(await hosted.mutation(create, { run }));
    const args = { paper, paginationOpts: { numItems: 100, cursor: null } };
    const counts = { answers: 0, lacking: 0, refused: 0 };
    const refusals = new Set<string>();
    const refused = (error: unknown) => {
      counts.refused += 1;
      const message = `${stage}: ${error instanceof Error ? error.message : String(error)}`;
      refusals.add(message);
      if (message.includes("is not disclosed locally") && failures.length < 20)
        failures.push(`${message} (refused on the device while online)`);
    };
    const seen = (who: string) => (answer: unknown) => {
      counts.answers += 1;
      for (const row of (answer as { page: Block[] }).page) {
        if (Object.hasOwn(row, "content")) continue;
        counts.lacking += 1;
        if (failures.length < 20)
          failures.push(`${stage}: ${who} answered ${row._id} without its content`);
      }
    };
    const unwatches = [b.watch(page, args, seen("b")), a.watch(page, args, seen("a"))];
    await b.until(page, args, () => true);

    stage = "hosted";
    let after: string | null = null;
    for (let n = 0; n < 20; n += 1) {
      const id: string = String(
        await hosted.mutation(insert, { paper, after, text: `hosted ${n}` }),
      );
      after = id;
      await hosted.mutation(type, { id, text: `hosted ${n}!`, base: `hosted ${n}` });
    }
    await Promise.all([a.idle(), b.idle()]);

    stage = "device";
    for (let n = 0; n < 20; n += 1) {
      const id: string = String(await a.mutation(insert, { paper, after, text: "" }));
      after = id;
      let text = "";
      for (const scalar of `typed ${n}`) {
        const base = text;
        text += scalar;
        await a.mutation(type, { id, text, base });
      }
    }
    await Promise.all([a.idle(), b.idle()]);

    stage = "own";
    const held = (await b.query(page, args)) as { page: Block[] };
    for (const row of held.page) {
      const from = row.content?.text ?? "";
      await b.mutation(type, { id: row._id, text: `${from}+`, base: from });
    }
    await Promise.all([a.idle(), b.idle()]);

    stage = "concurrent";
    const empties: string[] = [];
    for (let n = 0; n < 10; n += 1)
      empties.push(String(await hosted.mutation(insert, { paper, after: null, text: "" })));
    await Promise.all(
      empties.map(async (id, n) => {
        let mine = "";
        for (let k = 0; k < 6; k += 1) {
          const base = mine;
          mine += String(k);
          const typed = Promise.all([
            b.mutation(type, { id, text: mine, base }).catch(refused),
            hosted.mutation(type, { id, text: `h${n}${k}`, base: k === 0 ? "" : `h${n}${k - 1}` }),
          ]);
          if (n === 0 && k === 1) {
            b.network.cut();
            b.network.raise();
          }
          await typed;
        }
      }),
    );
    await Promise.all([a.idle(), b.idle()]);

    stage = "reconnected";
    for (let round = 0; round < 3; round += 1) {
      const typing = held.page.slice(0, 10).map(async (row, n) => {
        await hosted.mutation(type, { id: row._id, text: `r${round}${n}` });
        await b.mutation(type, { id: row._id, text: `b${round}${n}` }).catch(refused);
      });
      a.network.cut();
      b.network.cut();
      a.network.raise();
      b.network.raise();
      await Promise.all(typing);
      await Promise.all([a.idle(), b.idle()]);
    }

    stage = "settled";
    const settled = (await b.query(page, args)) as { page: Block[] };
    if (settled.page.length !== 50)
      failures.push(`settled: b answers ${settled.page.length} blocks of 50`);
    for (const unwatch of unwatches) unwatch();
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "copied",
      phase: "once",
      ops: counts.answers,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts,
      refusals: [...refusals],
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.copied.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    console.log(JSON.stringify(counts), JSON.stringify([...refusals]), JSON.stringify(failures));
    await Promise.all([a.destroy(), b.destroy()]);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
