import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Minted } from "../src/lib/minted";
import { type Rich, stamp } from "../../../demos/notes/lib/rich";
import type { Row } from "./verdict";
import { Replica } from "./linear/replica";
import { FOREIGN } from "./linear/tamper";
import { ResetCheck } from "./reset";
import type { Venue } from "./search";
import type { Born, Cut } from "../../../docs/spec/fields/merge.yaml";
import type { Unheld } from "../../../docs/spec/mutations/online.yaml";
import type { NoLoss } from "../../../docs/spec/principles.yaml";
import type { Named } from "../../../docs/spec/storage/ids.md";
import type { Unreturned } from "../../../docs/spec/sync/pages.yaml";
import type { Settles } from "../../../docs/spec/sync/push.yaml";
import type { Epoch } from "../../../docs/spec/sync/reset.md";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const split = makeFunctionReference<"mutation">("papers:split");
const merge = makeFunctionReference<"mutation">("papers:merge");
const outline = makeFunctionReference<"query">("papers:outline");
const get = makeFunctionReference<"query">("papers:get");
const page = makeFunctionReference<"query">("papers:page");

type Block = { _id: string; content: Rich; stamp?: number; seen?: { stamp?: number } };
type Page = { page: Block[]; isDone: boolean };

/** What one side shows of the paper: each block's text in the body's order. */
const shown = (order: readonly string[], blocks: readonly Block[]): (string | null)[] =>
  order.map((id) => blocks.find((block) => block._id === id)?.content.text ?? null);

/** Whether a block shows its text apart from the `stamp` the write of it set ({@link Cut}). */
const apart = (block: Block): boolean =>
  block.stamp !== undefined &&
  (block.seen?.stamp !== block.stamp || stamp(block.content) !== block.stamp);

/**
 * The `blocks` product check: Principles 1, 4 and 5 for the notes demo's block editor
 * (`linear/convex/papers.ts`, shaped as `demos/notes/convex/blocks.ts`). Two devices on the addon
 * in this process against the private backend `run.ts --race product` deployed the bench's
 * application to. Device B holds the paper's outline and its first page of blocks as a watch, as
 * the demos' editors do, and device A the paper itself too, as a screen showing its title does
 * ({@link Unreturned}). Device A, as a typist presses Enter and types on, inserts a first block
 * and types into it a keystroke at a time, splits it, types into the block the split answered,
 * splits that, inserts an empty block after the last and types into it, never waiting for the
 * deployment. Then, as the web demo's typist does, it types a word into a new block, presses Enter
 * inside it, types at the start of the block the split answered, presses Enter there and types on,
 * still never waiting, and splits another word, waits for idle and types at the start of the
 * block that split answered: each of those writes reaches text the device adopted into a block it
 * inserted, before its insert settled or before the field landed ({@link Born}). Once A reads `online` and `idle`, A, the deployment and B's watch must each show
 * exactly the blocks typed, in the body's order and with every keystroke, each ending on its event,
 * and no write of A's settles refused ({@link NoLoss}): its `lost` counts the refused writes and
 * the blocks any side shows wrong. No answer of A's own watch shows a block's text apart from the
 * `stamp` and `seen.stamp` the write of it set, for one record wrote all three ({@link Cut}). Then the
 * deployment's state is stamped with another contract while both stand open, and A, its network cut
 * so that it learns of the stamp only after them, types on into new blocks: its reset ran under the
 * store, which must replay those writes and converge again ({@link Epoch}), though the first
 * answer of a replayed push is lost with its socket (`tamper.ts`, `answer`): the resend's answer
 * from the receipt must hold A's idle until each field it waits in brings its entry
 * ({@link Settles}). No answer
 * of B's watch names a block by an id A minted ({@link Named}). Last, A inserts into a paper it
 * holds nothing of and types into the block the deployment answered before any page delivers it
 * ({@link Unheld}). It writes `PREFIX.backend.SCALE.blocks.json` and exits 1 when red.
 */
export class BlocksCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`blocks: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    const a = new Replica(join(stores, `blocks-${run}`, "a.db"), url);
    const b = new Replica(join(stores, `blocks-${run}`, "b.db"), url);
    await Promise.all([a.open(true), b.open(true)]);

    await Promise.all([a.idle(), b.idle()]);

    stage = "create";
    const paper = String(await hosted.mutation(create, { run }));

    stage = "watch";
    a.watch(get, { paper }, () => {});
    await a.until(get, { paper }, (held) => held !== null);
    a.watch(outline, { paper }, () => {});
    let torn = 0;
    let parted: string | undefined;
    a.watch(page, { paper, paginationOpts: { numItems: 100, cursor: null } }, (answer: Page) => {
      for (const block of answer.page.filter(apart)) {
        torn += 1;
        parted ??= `${stage}: ${JSON.stringify(block.content.text)} under stamp ${block.stamp}, seen ${JSON.stringify(block.seen)}`;
      }
    });
    await a.until(outline, { paper }, () => true);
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
    const leading = async (id: string, rest: string, typed: string): Promise<string> => {
      let text = rest;
      for (let at = 1; at <= typed.length; at++) {
        const base = text;
        text = typed.slice(0, at) + rest;
        await a.mutation(type, { id, text, base });
        writes += 1;
      }
      return text;
    };
    const alpha = String(await a.mutation(insert, { paper, after: fourth, text: "" }));
    const soup = await typing(alpha, "", "Alphabet soup");
    const bet = String(await a.mutation(split, { id: alpha, at: 5, base: soup }));
    const xy = await leading(bet, "bet soup", "Xy ");
    const gamma = String(await a.mutation(split, { id: bet, at: 3, base: xy }));
    await leading(gamma, "bet soup", "Gamma");
    const delta = String(await a.mutation(insert, { paper, after: gamma, text: "" }));
    const word = await typing(delta, "", "Deltaepsilon");
    const epsilon = String(await a.mutation(split, { id: delta, at: 5, base: word }));
    await a.idle();
    await leading(epsilon, "epsilon", "Zeta ");
    writes += 5;
    const ids = [first, second, third, fourth, alpha, bet, gamma, delta, epsilon];
    const entered = ["Alpha", "Xy ", "Gammabet soup", "Delta", "Zeta epsilon"];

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
    /** The blocks of `shows` whose text is not the one `expected` names at its place. */
    const wrong = (shows: readonly (string | null)[], expected: readonly string[]): number =>
      Math.max(shows.length, expected.length) -
      expected.filter((text, at) => shows[at] === text).length;
    /** A idle, then the deployment, A and B's watch each showing exactly the blocks `expected`. */
    /** What a side shows, each text past 120 scalars cut to its ends and its length. */
    const brief = (shows: readonly (string | null)[]): string =>
      JSON.stringify(
        shows.map((text) =>
          text !== null && text.length > 120
            ? `${text.slice(0, 40)}…(${text.length})…${text.slice(-40)}`
            : text,
        ),
      );
    const converged = async (expected: readonly string[]) => {
      await a.idle();
      const deviceA = await read((query, args) => a.query(query, args as never));
      const there = await read((query, args) => hosted.query(query, args as never));
      for (const [side, shows] of [
        ["device A", deviceA.shown],
        ["the deployment", there.shown],
      ] as const)
        if (wrong(shows, expected) > 0)
          failures.push(`${stage}: ${side} shows ${brief(shows)}, not ${brief(expected)}`);
      const held = deviceA.blocks.filter(apart);
      if (held.length > 0)
        failures.push(
          `${stage}: A reads idle holding ${held.length} block(s) apart from their stamps, first ${JSON.stringify(held[0])}`,
        );
      if (JSON.stringify(there.shown) !== JSON.stringify(deviceA.shown))
        failures.push(
          `${stage}: A reads idle while the deployment holds ${brief(there.shown)} and A shows ${brief(deviceA.shown)}`,
        );
      const want = JSON.stringify(there.shown);
      await new Promise<void>((resolve) => {
        changed = () => {
          if (JSON.stringify(shown(watched.order, watched.blocks)) === want) resolve();
        };
        changed();
      });
      const deviceB = shown(watched.order, watched.blocks);
      if (JSON.stringify(deviceB) !== want)
        failures.push(
          `${stage}: B's watch answers ${brief(deviceB)}, the deployment ${brief(there.shown)}`,
        );
      return {
        deviceA: deviceA.shown,
        hosted: there.shown,
        deviceB,
        wrong: Math.max(
          wrong(deviceA.shown, expected),
          wrong(there.shown, expected),
          wrong(deviceB, expected),
        ),
      };
    };
    stage = "settle";
    const settled = await converged([
      "This is someone typing",
      "I am king",
      "",
      "this is not actually syncing",
      ...entered,
    ]);

    stage = "messy";
    const erasing = async (id: string, from: string, count: number): Promise<string> => {
      let text = from;
      for (let at = 0; at < count; at++) {
        const base = text;
        text = Array.from(text).slice(0, -1).join("");
        await a.mutation(type, { id, text, base });
        writes += 1;
      }
      return text;
    };
    stage = "emptied";
    const above = String(await a.mutation(insert, { paper, after: null, text: "" }));
    let shownAbove = await typing(above, "", "rfive");
    const slash = String(await a.mutation(split, { id: above, at: 5, base: shownAbove }));
    await typing(slash, "", "/ima");
    await a.idle();
    await a.mutation(type, { id: slash, text: "", base: "/ima" });
    writes += 2;
    await a.idle();
    await a.mutation(merge, { id: slash, into: above });
    writes += 1;
    shownAbove = await typing(above, shownAbove, "a");
    const emptied = await converged([
      shownAbove,
      "This is someone typing",
      "I am king",
      "",
      "this is not actually syncing",
      ...entered,
    ]);

    stage = "messy";
    const five = String(await a.mutation(insert, { paper, after: null, text: "" }));
    let kept = await typing(five, "", "five");
    const ve = String(await a.mutation(split, { id: five, at: 2, base: kept }));
    await a.mutation(merge, { id: ve, into: five });
    writes += 3;
    for (let round = 0; round < 4; round++) {
      const line = String(await a.mutation(split, { id: five, at: kept.length, base: kept }));
      let typed = await typing(line, "", "/image");
      if (round === 1) a.network.cut();
      if (round === 3) await a.idle();
      typed = await erasing(line, typed, 6);
      if (round === 1) a.network.raise();
      typed = await typing(line, typed, "/");
      typed = await erasing(line, typed, 1);
      typed = await typing(line, typed, "image/");
      typed = await erasing(line, typed, typed.length);
      if (round === 2) await a.idle();
      await a.mutation(merge, { id: line, into: five });
      writes += 2;
      kept = await typing(five, kept, "/image");
    }
    const messy = await converged([
      kept,
      shownAbove,
      "This is someone typing",
      "I am king",
      "",
      "this is not actually syncing",
      ...entered,
    ]);

    stage = "rekeyed";
    const prose = (length: number, salt: number): string =>
      Array.from({ length }, (_, at) => String.fromCharCode(97 + ((at * 7 + salt) % 26))).join("");
    const big = String(await a.mutation(insert, { paper, after: null, text: "" }));
    let whole = prose(20_000, 1);
    await a.mutation(type, { id: big, text: whole, base: "" });
    writes += 2;
    for (let round = 0; round < 4; round++) {
      const at = Math.floor(Array.from(whole).length / 2);
      const tail = String(await a.mutation(split, { id: big, at, base: whole }));
      let rest = Array.from(whole).slice(at).join("");
      whole = Array.from(whole).slice(0, at).join("");
      if (round === 1) await a.idle();
      rest = await typing(tail, rest, "xy");
      rest = await erasing(tail, rest, 1);
      if (round === 2) await a.idle();
      await a.mutation(merge, { id: tail, into: big });
      writes += 2;
      whole += rest;
      whole = await typing(big, whole, "ok");
      const pasted = whole + prose(14_000, round + 2);
      await a.mutation(type, { id: big, text: pasted, base: whole });
      writes += 1;
      whole = pasted;
      if (round === 3) await a.idle();
      whole = await erasing(big, whole, 2);
    }
    const rekeyed = await converged([
      whole,
      kept,
      shownAbove,
      "This is someone typing",
      "I am king",
      "",
      "this is not actually syncing",
      ...entered,
    ]);

    stage = "reset";
    await a.tamper("answer");
    a.network.cut();
    await ResetCheck.stamp({ wire: FOREIGN, reset: false });
    const fifth = String(await a.mutation(insert, { paper, after: null, text: "" }));
    const typed = await typing(fifth, "", "after the reset");
    const sixth = String(await a.mutation(split, { id: fifth, at: typed.length, base: typed }));
    await typing(sixth, "", "and still typing");
    a.network.raise();
    ids.push(fifth, sixth);
    const reset = await converged([
      "after the reset",
      "and still typing",
      whole,
      kept,
      shownAbove,
      "This is someone typing",
      "I am king",
      "",
      "this is not actually syncing",
      ...entered,
    ]);
    const dropped = await a.tamper(null);
    if (dropped !== 1) failures.push(`${stage}: ${dropped} push answers lost, not 1`);

    stage = "unheld";
    const other = String(await hosted.mutation(create, { run }));
    const lone = String(await a.mutation(insert, { paper: other, after: null, text: "" }));
    await typing(lone, "", "unheld");
    ids.push(lone);
    a.watch(outline, { paper: other }, () => {});
    a.watch(page, { paper: other, paginationOpts: { numItems: 100, cursor: null } }, () => {});
    await a.idle();
    const unheld = {
      deviceA: (await read((query, args) => a.query(query, args as never), other)).shown,
      hosted: (await read((query, args) => hosted.query(query, args as never), other)).shown,
    };
    for (const [side, shows] of Object.entries(unheld))
      if (JSON.stringify(shows) !== JSON.stringify(["unheld"]))
        failures.push(`${stage}: ${side} shows ${JSON.stringify(shows)}, not ["unheld"]`);
    clearTimeout(guard);
    await Promise.all([a.destroy(), b.destroy()]);

    const refused = a.settled.filter(({ outcome }) => outcome !== "applied");
    for (const { function: name, mutation, outcome, code, cause } of refused)
      failures.push(
        `${String(name)} ${String(mutation)} settled ${String(outcome)} ${String(code)}: ${String(cause)}`,
      );
    if (torn > 0)
      failures.push(`A's watch answered ${torn} block(s) apart from their stamps, first ${parted}`);
    const flipped = a.unclaimed;
    if (flipped > 0)
      failures.push(`${flipped} of A's writes settled and were then refused by a held field`);
    const lost =
      refused.length +
      flipped +
      settled.wrong +
      emptied.wrong +
      messy.wrong +
      rekeyed.wrong +
      reset.wrong;
    for (const at of new Set(minted))
      failures.push(
        `${at}: B's watch answered ${minted.filter((was) => was === at).length} outlines naming a minted id`,
      );
    for (const failure of failures) console.error(`blocks: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "blocks",
      ops: writes,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      ids,
      settled,
      emptied,
      messy,
      rekeyed: {
        ...rekeyed,
        deviceA: rekeyed.deviceA.slice(1),
        hosted: rekeyed.hosted.slice(1),
        deviceB: rekeyed.deviceB.slice(1),
      },
      reset,
      dropped,
      unheld,
      answers: answers.length,
      minted: minted.length,
      check: {
        pass: failures.length === 0,
        failures,
        lost,
        intended: { rejected: 0 },
        happened: { rejected: refused.length + flipped },
      },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.blocks.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
