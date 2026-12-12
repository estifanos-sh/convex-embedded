import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import type { Row } from "./verdict";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import type { Named } from "../../../docs/spec/storage/ids.md";
import type { Unpaired } from "../../../docs/spec/fields/lineage.yaml";
import type { Born, Hosted } from "../../../docs/spec/fields/log.yaml";
import type { Holds, Unlogged } from "../../../docs/spec/fields/merge.yaml";
import type { Unheld } from "../../../docs/spec/mutations/online.yaml";
import type { Unreturned } from "../../../docs/spec/sync/pages.yaml";
import type { Withheld } from "../../../docs/spec/fields/disclosure.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const outline = makeFunctionReference<"query">("papers:outline");
const get = makeFunctionReference<"query">("papers:get");
const page = makeFunctionReference<"query">("papers:page");
const fill = makeFunctionReference<"mutation">("kinds:fill");
const grow = makeFunctionReference<"mutation">("kinds:grow");
const arrange = makeFunctionReference<"mutation">("papers:arrange");
const kinds = makeFunctionReference<"query">("kinds:get");

type Page = { page: { _id: string }[]; isDone: boolean };

/** Whether `id` is an id a replica minted (`<table>|<hex>`), which no deployment row is filed under. */
const minted = (id: string) => id.includes("|");

/**
 * The `minted` product check: {@link Named} for a burst of inserts, each writing the new row's id
 * into a collaborative list of a parent (`linear/convex/papers.ts`, the notes demo's
 * `blocks:insert`). Devices on the addon in this process against the private backend `run.ts
 * --race product` deployed the bench's application to.
 *
 * Device A holds two papers the deployment created and their outlines as watches, as the demos'
 * editors hold a document whole beside its outline ({@link Unreturned}), and inserts 40 blocks
 * into each, each after the last, never waiting for the deployment: online into the first,
 * offline into the second, then offline inserts a `kinds` row with an item in its list and grows
 * the list by an index read, naming no id, so both records go in one push and the deployment holds
 * all four items ({@link Born}). Once A reads `online` and `idle`, a fresh
 * device B, holding nothing, reads each paper's outline by a query call and a
 * watch of the outline beside one of the paper, as A holds it, holding no page of its blocks:
 * every answer B gives, every answer the
 * deployment gives and A's own read must name each block by the hosted id the deployment files it
 * under, no id a replica minted, in the order A wrote. The body's list of block ids is a held
 * field ({@link Holds}): it has no log ({@link Unlogged}), so no device follows one or is fed its
 * entries, and every chunk answer names A's blocks by the hosted ids the deployment files them
 * under. Then B inserts a block first in the first paper; while B's watch of the first paper
 * stands, A inserts 10 blocks one at a time, 360 more, and 10 more one at a time: every later
 * answer B gives names no minted id, the last is the deployment's outline, and the pairs B receives
 * per change (the `named` text of its answers, none while only chunks cross) at 410 ids stay
 * within twice those at 41 ({@link Named}). Last, a fresh device C holds the second paper and its
 * outline and inserts a block first in it, A inserts a block last and then takes it out and places
 * it first, and C's watch must answer the deployment's outline, naming no minted id. A fresh device E holding
 * the first paper's outline alone, which withholds the paper, inserts into it by the deployment's
 * run online ({@link Unheld}) and, offline, once the deployment is reached ({@link Withheld}).
 * Then B appends a block to the second paper and reverses it, and a fresh device D writes three of
 * A's blocks, by the hosted ids a plain query gave it, into a third paper, which A, D and A reverse
 * in turn ({@link Unpaired}): each write's outline is the deployment's on A and the writer, names no
 * minted id, and archives no revision. A write a device holding no block runs on the deployment
 * shows in the deployment's queries at the fold, after its call answered ({@link Hosted}), so each
 * deployment outline is read from a subscription once it answers the write. It writes
 * `PREFIX.backend.SCALE.minted.json` and exits 1 when red.
 */
export class MintedCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const blocks = 40;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`minted: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const watcher = new ConvexClient(url);
    /** The deployment's outline of `paper` once it answers one `held` holds: a write a call ran
     * on the deployment shows in its queries at the fold, after its call answered ({@link Hosted}). */
    const deployed = (paper: string, held: (order: string[]) => boolean): Promise<string[]> =>
      new Promise((resolve) => {
        const stop = watcher.onUpdate(outline, { paper }, (order: string[]) => {
          if (!held(order)) return;
          stop();
          resolve(order);
        });
      });
    const a = new Replica(join(stores, `minted-${run}`, "a.db"), url);
    // The pairs device B receives (docs/spec/storage/ids.md, Named): each `named` array a feed
    // answer or an opened snapshot carries, counted as the JSON text that crossed.
    const received = { pairs: 0, bytes: 0, tails: 0 };
    const tally = (held: unknown): void => {
      if (Array.isArray(held)) for (const item of held) tally(item);
      else if (held !== null && typeof held === "object")
        for (const [key, item] of Object.entries(held)) {
          if (key === "named" && Array.isArray(item)) {
            received.pairs += item.length;
            received.bytes += JSON.stringify(item).length;
          } else {
            if (key === "tails" && Array.isArray(item))
              received.tails += item.filter((tail) => tail !== null).length;
            tally(item);
          }
        }
    };
    const b = new Replica(join(stores, `minted-${run}`, "b.db"), url, {
      taps: {
        received: (text) => tally(JSON.parse(text)),
      },
    });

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
    await a.open(true);
    await bounded(
      "device A to come online",
      a.idle().then(() => true),
    );

    stage = "burst";
    const papers = [
      String(await hosted.mutation(create, { run })),
      String(await hosted.mutation(create, { run })),
    ];
    for (const paper of papers) {
      a.watch(outline, { paper }, () => {});
      a.watch(get, { paper }, () => {});
    }
    await Promise.all(
      papers.flatMap((paper) => [
        a.until(outline, { paper }, () => true),
        a.until(get, { paper }, () => true),
      ]),
    );
    let writes = 0;
    for (const [index, paper] of papers.entries()) {
      if (index === 1) a.network.cut();
      let after: string | null = null;
      for (let at = 0; at < blocks; at++) {
        after = String(await a.mutation(insert, { paper, after, text: `b${at}` }));
        writes += 1;
      }
      if (index === 1) {
        await a.mutation(fill, { run, list: 1, tree: 1 });
        await a.mutation(grow, { run, count: 3 });
        a.network.raise();
      }
    }
    await bounded(
      "device A to read online and idle",
      a.idle().then(() => true),
    );

    stage = "read";
    const offline = (await hosted.query(kinds, { run })) as { nested: { list?: unknown[] } } | null;
    if (offline?.nested.list?.length !== 4)
      failures.push(
        `read: the list grown offline after its row's insert holds ${offline?.nested.list?.length ?? "no row"}`,
      );
    const there = await Promise.all(
      papers.map(async (paper) => (await hosted.query(outline, { paper })) as string[]),
    );
    const rows = await Promise.all(
      papers.map(async (paper) => {
        const answer = (await hosted.query(page, {
          paper,
          paginationOpts: { numItems: 100, cursor: null },
        })) as Page;
        return new Set(answer.page.map((row) => row._id));
      }),
    );
    const report: Record<string, unknown>[] = [];
    const watched = papers.map((): string[][] => []);
    await b.open(true);
    await bounded(
      "device B to come online",
      b.idle().then(() => true),
    );
    for (const [index, paper] of papers.entries()) {
      const deployment = there[index] ?? [];
      const filed = rows[index] ?? new Set<string>();
      const answers = watched[index] ?? [];
      b.watch(outline, { paper }, (order: string[]) => answers.push(order));
      b.watch(get, { paper }, () => {});
      const called = (await b.query(outline, { paper })) as string[];
      await bounded(
        "device B to read online and idle",
        b.idle().then(() => true),
      );
      const deviceA = (await a.query(outline, { paper })) as string[];
      const sides: [string, readonly string[]][] = [
        ["the deployment", deployment],
        ["device A", deviceA],
        ["device B's call", called],
        ...answers.map((answer, at): [string, string[]] => [
          `device B's watch answer ${at}`,
          answer,
        ]),
      ];
      const counts = Object.fromEntries(
        sides.map(([side, ids]) => [
          side,
          {
            ids: ids.length,
            minted: ids.filter(minted).length,
            unfiled: ids.filter((id) => !filed.has(id)).length,
          },
        ]),
      );
      if (deployment.length !== blocks || deployment.some((id) => !filed.has(id)))
        failures.push(
          `paper ${index}: the deployment's outline names ${deployment.length} ids, ${deployment.filter((id) => !filed.has(id)).length} filed under no row of its ${filed.size}`,
        );
      for (const [side, ids] of sides.slice(1))
        if (JSON.stringify(ids) !== JSON.stringify(deployment))
          failures.push(
            `paper ${index}: ${side} names ${ids.filter(minted).length} minted and ${ids.filter((id) => !filed.has(id)).length} unfiled ids of ${ids.length}, not the deployment's ${deployment.length}`,
          );
      if (answers.length === 0) failures.push(`paper ${index}: device B's watch never answered`);
      report.push({ paper: index, counts, watchAnswers: answers.length });
    }

    stage = "more";
    const [first] = papers;
    const held = watched[0] ?? [];
    let after = (there[0] ?? []).at(-1) ?? null;
    await b.mutation(insert, { paper: first, after: null, text: "b" });
    await bounded(
      "device B to read online and idle",
      b.idle().then(() => true),
    );
    const before = held.length;
    let length = blocks + 1;
    const shown = (ids: number) =>
      bounded(
        `device B's watch to answer ${ids} ids`,
        b.until(outline, { paper: first }, (order: string[]) => order.length >= ids),
      );
    /** Ten inserts one at a time, each shown on B before the next: the pairs B received per change. */
    const counted = async (label: string) => {
      const from = { ...received };
      for (let at = 0; at < 10; at++) {
        after = String(await a.mutation(insert, { paper: first, after, text: `${label}${at}` }));
        writes += 1;
        length += 1;
        await shown(length);
      }
      return {
        ids: length - 10,
        pairsPerChange: (received.pairs - from.pairs) / 10,
        bytesPerChange: (received.bytes - from.bytes) / 10,
        tailsPerChange: (received.tails - from.tails) / 10,
      };
    };
    const atN = await counted("n");
    for (let burst = 0; burst < 9; burst++) {
      for (let at = 0; at < blocks; at++) {
        after = String(await a.mutation(insert, { paper: first, after, text: `grow${at}` }));
        writes += 1;
        length += 1;
      }
      await bounded(
        "device A to read online and idle",
        a.idle().then(() => true),
      );
    }
    await shown(length);
    const at10N = await counted("m");
    await bounded(
      "device A to read online and idle",
      a.idle().then(() => true),
    );
    const grown = (await hosted.query(outline, { paper: first })) as string[];
    await bounded(
      "device B's watch to answer the deployment's outline",
      b.until(
        outline,
        { paper: first },
        (order: string[]) => JSON.stringify(order) === JSON.stringify(grown),
      ),
    );
    const later = held.slice(before);
    const stood = later.filter((answer) => answer.some(minted)).length;
    if (grown.length !== length || grown.some(minted))
      failures.push(
        `${stage}: the deployment's outline names ${grown.length} ids of ${length}, ${grown.filter(minted).length} minted`,
      );
    if (stood > 0)
      failures.push(
        `${stage}: ${stood} of device B's ${later.length} later answers name a minted id`,
      );
    if (at10N.bytesPerChange > 2 * Math.max(atN.bytesPerChange, 1))
      failures.push(
        `${stage}: B receives ${at10N.bytesPerChange} bytes of pairs per change at ${at10N.ids} ids, ${atN.bytesPerChange} at ${atN.ids}`,
      );
    report.push({
      paper: 0,
      laterAnswers: later.length,
      mintedAnswers: stood,
      pairs: { atN, at10N, total: received },
    });

    stage = "second";
    const second = papers[1] ?? "";
    const c = new Replica(join(stores, `minted-${run}`, "c.db"), url);
    await c.open(true);
    await bounded(
      "device C to come online",
      c.idle().then(() => true),
    );
    const outlined: string[][] = [];
    const answered = (settled: (order: string[]) => boolean) =>
      c.until(outline, { paper: second }, settled);
    c.watch(outline, { paper: second }, (order: string[]) => outlined.push(order));
    c.watch(get, { paper: second }, () => {});
    await bounded(
      "device C's watch to answer the outline",
      answered((order) => order.length === blocks),
    );
    await c.mutation(insert, { paper: second, after: null, text: "c" });
    await bounded(
      "device C to read online and idle",
      c.idle().then(() => true),
    );
    const landed = await bounded(
      "device C's watch to answer its block beside A's, by their hosted ids",
      answered((order) => order.length === blocks + 1 && !order.some(minted)),
    );
    const last =
      (await bounded(
        "the deployment's outline to hold C's block",
        deployed(second, (order) => order.length === blocks + 1),
      )) ?? [];
    await a.mutation(insert, { paper: second, after: last.at(-1) ?? null, text: "u" });
    writes += 1;
    await bounded(
      "device A to read online and idle",
      a.idle().then(() => true),
    );
    const hostedA = await bounded(
      "device C's watch to answer A's block by its hosted id",
      answered((order) => order.length === blocks + 2 && !order.some(minted)),
    );
    const moved =
      (await bounded(
        "the deployment's outline to hold A's block",
        deployed(second, (order) => order.length === blocks + 2),
      )) ?? [];
    const placed = [...moved.slice(-1), ...moved.slice(0, -1)];
    for (const ids of [moved.slice(0, -1), placed]) {
      await a.mutation(arrange, { paper: second, ids });
      writes += 1;
      await bounded(
        "device A to read online and idle",
        a.idle().then(() => true),
      );
    }
    const deployment = JSON.stringify(
      await bounded(
        "the deployment's outline to hold A's block placed first",
        deployed(second, (order) => JSON.stringify(order) === JSON.stringify(placed)),
      ),
    );
    const renamed = await bounded(
      "device C's watch to answer the deployment's outline",
      answered((order) => JSON.stringify(order) === deployment),
    );
    report.push({
      paper: 1,
      landed: landed !== undefined,
      shown: hostedA !== undefined,
      answers: outlined.length,
      stillMinted: renamed === undefined ? (outlined.at(-1)?.filter(minted).length ?? 0) : 0,
    });

    stage = "withheld";
    const e = new Replica(join(stores, `minted-${run}`, "e.db"), url);
    await e.open(true);
    await bounded(
      "device E to come online",
      e.idle().then(() => true),
    );
    e.watch(outline, { paper: first }, () => {});
    await bounded(
      "device E's outline to answer",
      e.until(outline, { paper: first }, () => true),
    );
    const answer = (called: Promise<unknown>) =>
      called.then(
        (id) => (minted(String(id)) ? "minted" : "hosted"),
        (error: unknown) => (error instanceof EmbeddedError ? error.code : String(error)),
      );
    const reachable = await bounded(
      "the deployment to answer device E's insert",
      answer(e.mutation(insert, { paper: first, after: null, text: "e" })),
    );
    await bounded(
      "device E to read online and idle",
      e.idle().then(() => true),
    );
    e.network.cut();
    await e.replication((state) => state.status === "offline");
    const owed = e.inflight();
    let cut = "unanswered";
    const sent = answer(e.mutation(insert, { paper: first, after: null, text: "e" })).then(
      (answered) => {
        cut = answered;
        return answered;
      },
    );
    await bounded(
      "device E's offline insert to count in flight",
      Promise.race([sent, e.reach(({ session }) => session.inflightMutations > owed)]),
    );
    const waited = cut;
    e.network.raise();
    const reached = await bounded("the deployment to answer device E's offline insert", sent);
    if (reachable !== "hosted")
      failures.push(
        `${stage}: online, an insert naming the paper E's outline withholds answered ${reachable}, not the deployment's id`,
      );
    if (waited !== "unanswered" || reached !== "hosted")
      failures.push(
        `${stage}: offline, an insert naming the paper E's outline withholds answered ${waited}, and ${String(reached)} once the deployment was reached, not the deployment's id then`,
      );
    report.push({ paper: 0, withheld: { online: reachable, offline: waited, reached } });
    await e.destroy();

    stage = "foreign";
    const foreign: Record<string, unknown>[] = [];
    /** `write` on `device`, then the deployment's outline of `paper`, which A and `device` must answer. */
    const written = async (
      label: string,
      device: Replica,
      paper: string,
      write: () => Promise<unknown>,
      expected: (order: readonly string[]) => boolean,
    ) => {
      const from = device.retained.length;
      const fromA = a.retained.length;
      await write();
      await bounded(
        `device ${label} to read online and idle`,
        device.idle().then(() => true),
      );
      const wrote =
        (await bounded(
          `the deployment's outline to hold ${label}'s write`,
          deployed(paper, expected),
        )) ?? ((await hosted.query(outline, { paper })) as string[]);
      const matches = (order: unknown) => JSON.stringify(order) === JSON.stringify(wrote);
      const shownA = await bounded(
        `device A to answer ${label}'s write`,
        a.until(outline, { paper }, matches),
      );
      const shown = await bounded(
        `device ${label} to answer its own write`,
        device.until(outline, { paper }, matches),
      );
      if (!expected(wrote) || wrote.some(minted))
        failures.push(
          `${stage} ${label}: the deployment's outline is ${wrote.length} ids, ${wrote.filter(minted).length} minted, not the write`,
        );
      const archived =
        device.retained.length - from + (device === a ? 0 : a.retained.length - fromA);
      if (archived > 0)
        failures.push(
          `${stage} ${label}: ${archived} revisions archived, the write Head'ed or was refused`,
        );
      foreign.push({
        label,
        archived,
        ids: wrote.length,
        shownA: shownA !== undefined,
        shown: shown !== undefined,
      });
    };
    const prior = (await hosted.query(outline, { paper: second })) as string[];
    const same = (want: readonly string[]) => (order: readonly string[]) =>
      JSON.stringify(order) === JSON.stringify(want);
    await written(
      "B append",
      b,
      second,
      () => b.mutation(insert, { paper: second, after: prior.at(-1) ?? null, text: "b" }),
      (order) => order.length === prior.length + 1 && same(prior)(order.slice(0, prior.length)),
    );
    const appended = (await hosted.query(outline, { paper: second })) as string[];
    const reversed = [...appended].reverse();
    await written(
      "B reverse",
      b,
      second,
      () => b.mutation(arrange, { paper: second, ids: reversed }),
      same(reversed),
    );
    const third = String(await hosted.mutation(create, { run }));
    const d = new Replica(join(stores, `minted-${run}`, "d.db"), url);
    await d.open(true);
    await bounded(
      "device D to come online",
      d.idle().then(() => true),
    );
    a.watch(outline, { paper: third }, () => {});
    d.watch(outline, { paper: third }, () => {});
    await d.until(outline, { paper: third }, () => true);
    const loose = prior.slice(0, 3);
    await written(
      "D unpaired",
      d,
      third,
      () => d.mutation(arrange, { paper: third, ids: loose }),
      same(loose),
    );
    for (const [label, device] of [
      ["A reverse", a],
      ["D reverse", d],
      ["A reverse again", a],
    ] as const) {
      const order = ((await hosted.query(outline, { paper: third })) as string[]).reverse();
      await written(
        label,
        device,
        third,
        () => device.mutation(arrange, { paper: third, ids: order }),
        same(order),
      );
    }
    report.push({ paper: 1, foreign });
    clearTimeout(guard);
    await Promise.all([a.destroy(), b.destroy(), c.destroy(), d.destroy(), watcher.close()]);

    for (const failure of failures) console.error(`minted: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "minted",
      ops: writes,
    };
    const result = {
      browser: "node",
      rows: [row],
      scale,
      blocks,
      papers: report,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.minted.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(result, null, 2));
    }
    console.log(JSON.stringify(report));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
