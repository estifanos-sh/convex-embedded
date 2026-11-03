import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Minted } from "../src/lib/minted";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { FOREIGN } from "./linear/tamper";
import { ResetCheck } from "./reset";
import type { Setting } from "./search";
import type { Unheld } from "../../../docs/spec/mutations/online.yaml";
import type { Named } from "../../../docs/spec/storage/ids.md";
import type { Settles } from "../../../docs/spec/sync/push.yaml";
import type { Epoch } from "../../../docs/spec/sync/reset.md";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const split = makeFunctionReference<"mutation">("papers:split");
const outline = makeFunctionReference<"query">("papers:outline");
const page = makeFunctionReference<"query">("papers:page");

type Block = { _id: string; content: { text: string }; stamp?: number };
type Page = { page: Block[]; isDone: boolean };

/** What one side shows of the paper: each block's text in the body's order. */
const shown = (order: readonly string[], blocks: readonly Block[]): (string | null)[] =>
  order.map((id) => blocks.find((block) => block._id === id)?.content.text ?? null);

/**
 * The `blocks` product check: Principles 1, 4 and 5 for the notes demo's block editor
 * (`linear/convex/papers.ts`, shaped as `demos/notes/convex/blocks.ts`). Two devices on the addon
 * in this process against the private backend `run.ts --venue backend` deployed the bench's
 * application to. Device B holds the paper's outline and its first page of blocks as a watch, as
 * the demos' editors do. Device A, as a typist presses Enter and types on, inserts a first block
 * and types into it a keystroke at a time, splits it, types into the block the split answered,
 * splits that, inserts an empty block after the last and types into it, never waiting for the
 * deployment. Once A reads `online` and `idle`, the deployment must hold every block A shows with
 * its text, and B's watch must answer the same, each within `EMBEDDED_CHECKS_SETTLE_MS`. Then the
 * deployment's state is stamped with another contract while both stand open, and A, its network cut
 * so that it learns of the stamp only after them, types on into new blocks: its reset ran under the
 * store, which must replay those writes and converge again ({@link Epoch}), though the first
 * answer Heading a replayed record is lost with its socket (`tamper.ts`, `answer`): the resend's
 * answer from the receipt must hold A's idle until the Head is placed ({@link Settles}). No answer
 * of B's watch names a block by an id A minted ({@link Named}). Last, A inserts into a paper it
 * holds nothing of and types into the block the deployment answered before any page delivers it
 * ({@link Unheld}). It writes `PREFIX.backend.SCALE.blocks.json` and exits 1 when red.
 */
export class BlocksCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`blocks: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    const a = new Replica(join(stores, `blocks-${run}`, "a.db"), url);
    const b = new Replica(join(stores, `blocks-${run}`, "b.db"), url);
    await Promise.all([a.open(true), b.open(true)]);

    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const landed = await Promise.race([waited, late]);
      clearTimeout(timer);
      if (landed === undefined)
        failures.push(`${stage}: ${what} within ${settleMs} ms (${a.fault ?? b.fault ?? ""})`);
      return landed;
    };
    await bounded("the devices to come online", Promise.all([a.idle(), b.idle()]));

    stage = "create";
    const paper = String(await hosted.mutation(create, { run }));

    stage = "watch";
    a.watch(outline, { paper }, () => {});
    a.watch(page, { paper, paginationOpts: { numItems: 100, cursor: null } }, () => {});
    await bounded(
      "device A to hold the paper",
      a.until(outline, { paper }, () => true).then(() => true),
    );
    let watched: { order: string[]; blocks: Block[] } = { order: [], blocks: [] };
    const answers: string[] = [];
    const minted: string[] = [];
    let changed = (): void => {};
    b.watch(outline, { paper }, (order: string[]) => {
      if (order.some((id) => Minted.owner(id) !== undefined)) minted.push(stage);
      watched = { ...watched, order };
      answers.push(JSON.stringify(shown(watched.order, watched.blocks)));
      changed();
    });
    b.watch(page, { paper, paginationOpts: { numItems: 100, cursor: null } }, (answer: Page) => {
      watched = { ...watched, blocks: answer.page };
      answers.push(JSON.stringify(shown(watched.order, watched.blocks)));
      changed();
    });

    stage = "type";
    let writes = 6;
    const typing = async (id: string, from: string, typed: string): Promise<string> => {
      let text = from;
      for (const scalar of typed) {
        const base = text;
        text += scalar;
        await a.mutation(type, { id, text, base });
        writes += 1;
      }
      return text;
    };
    const first = String(await a.mutation(insert, { paper, after: null, text: "" }));
    const head = await typing(first, "", "This is someone typing");
    const second = String(await a.mutation(split, { id: first, at: head.length, base: head }));
    await typing(second, "", "I am king");
    const third = String(await a.mutation(split, { id: second, at: 9, base: "I am king" }));
    await typing(third, "", "");
    const fourth = String(await a.mutation(insert, { paper, after: third, text: "" }));
    await typing(fourth, "", "this is not actually syncing");
    const ids = [first, second, third, fourth];

    const read = async (
      side: (query: typeof outline, args: Record<string, unknown>) => Promise<unknown>,
      of = paper,
    ) => {
      const order = (await side(outline, { paper: of })) as string[];
      const { page: blocks } = (await side(page, {
        paper: of,
        paginationOpts: { numItems: 100, cursor: null },
      })) as Page;
      return { order, blocks, shown: shown(order, blocks) };
    };
    /** A idle, then the deployment, A and B's watch showing the same blocks, `expected` among them. */
    const converged = async (expected: readonly string[]) => {
      await bounded(
        "device A to read online and idle",
        a.idle().then(() => true),
      );
      const deviceA = await read((query, args) => a.query(query, args as never));
      const there = await read((query, args) => hosted.query(query, args as never));
      const missing = expected.filter((text) => !deviceA.shown.includes(text));
      if (missing.length > 0)
        failures.push(
          `${stage}: device A shows ${JSON.stringify(deviceA.shown)}, not ${JSON.stringify(missing)}`,
        );
      if (JSON.stringify(there.shown) !== JSON.stringify(deviceA.shown))
        failures.push(
          `${stage}: A reads idle while the deployment holds ${JSON.stringify(there.shown)} and A shows ${JSON.stringify(deviceA.shown)}`,
        );
      const want = JSON.stringify(there.shown);
      await bounded(
        `device B's watch to answer ${want}`,
        new Promise<true>((resolve) => {
          changed = () => {
            if (JSON.stringify(shown(watched.order, watched.blocks)) === want) resolve(true);
          };
          changed();
        }),
      );
      const deviceB = shown(watched.order, watched.blocks);
      if (JSON.stringify(deviceB) !== want)
        failures.push(
          `${stage}: B's watch answers ${JSON.stringify(deviceB)}, the deployment ${want}`,
        );
      return { deviceA: deviceA.shown, hosted: there.shown, deviceB };
    };
    stage = "settle";
    const settled = await converged([
      "This is someone typing",
      "I am king",
      "",
      "this is not actually syncing",
    ]);

    stage = "reset";
    await a.tamper("answer");
    a.network.cut();
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const fifth = String(await a.mutation(insert, { paper, after: null, text: "" }));
    const typed = await typing(fifth, "", "after the reset");
    const sixth = String(await a.mutation(split, { id: fifth, at: typed.length, base: typed }));
    await typing(sixth, "", "and still typing");
    a.network.raise();
    ids.push(fifth, sixth);
    const reset = await converged(["after the reset", "and still typing"]);
    const lost = await a.tamper(null);
    if (lost !== 1) failures.push(`${stage}: ${lost} Head'ed answers lost, not 1`);

    stage = "unheld";
    const other = String(await hosted.mutation(create, { run }));
    const lone = String(await a.mutation(insert, { paper: other, after: null, text: "" }));
    await typing(lone, "", "unheld");
    ids.push(lone);
    a.watch(outline, { paper: other }, () => {});
    a.watch(page, { paper: other, paginationOpts: { numItems: 100, cursor: null } }, () => {});
    await bounded(
      "device A to read online and idle",
      a.idle().then(() => true),
    );
    const unheld = {
      deviceA: (await read((query, args) => a.query(query, args as never), other)).shown,
      hosted: (await read((query, args) => hosted.query(query, args as never), other)).shown,
    };
    for (const [side, shows] of Object.entries(unheld))
      if (JSON.stringify(shows) !== JSON.stringify(["unheld"]))
        failures.push(`${stage}: ${side} shows ${JSON.stringify(shows)}, not ["unheld"]`);
    clearTimeout(guard);
    await Promise.all([a.destroy(), b.destroy()]);

    for (const at of new Set(minted))
      failures.push(
        `${at}: B's watch answered ${minted.filter((was) => was === at).length} outlines naming a minted id`,
      );
    for (const failure of failures) console.error(`blocks: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "blocks",
      phase: "once",
      ops: writes,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      ids,
      settled,
      reset,
      lost,
      unheld,
      answers: answers.length,
      minted: minted.length,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.blocks.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
