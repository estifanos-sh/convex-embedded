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
import type { Copied } from "../../../docs/spec/queries/watches.yaml";

const seedRows = makeFunctionReference<"mutation">("pulled:seed");
const spent = makeFunctionReference<"query">("controls:spent");
const seedNotes = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const whole = makeFunctionReference<"query">("notes:whole");
const ids = makeFunctionReference<"query">("notes:ids");
const control = makeFunctionReference<"query">("fieldlog:control");
const seedTitle = makeFunctionReference<"mutation">("titles:seed");
const editTitle = makeFunctionReference<"mutation">("titles:edit");
const pagedTitles = makeFunctionReference<"query">("titles:paged");
const seedTitles = makeFunctionReference<"mutation">("titles:seedMany");
const refsTitles = makeFunctionReference<"query">("titles:refs");

const SIZES = [100, 5000] as const;
const SEED_STEP = 1000;
const REFS = 500;
const REFS_STEP = 250;

type Spent = { ranges: number; documents: number; rows: number; lineages: number };
type Titles = { page: { _id: string; title: string }[]; continueCursor: string; isDone: boolean };
type Kept = { answers: number; shown: string; reached: () => void };

/** {@link FieldRef}, {@link Stateless}, {@link Deferred}, {@link Copied} */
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
    const reaches = (kept: Kept, target: string, what: string) =>
      bounded(
        new Promise<void>((resolve) => {
          kept.reached = () => kept.shown === target && resolve();
          kept.reached();
        }),
        what,
      );
    const unread: Kept = { answers: 0, shown: "", reached: () => {} };
    const stopUnread = b.watch(whole, { id }, (row) => {
      unread.answers += 1;
      unread.shown = text(row);
      unread.reached();
    });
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
    await reaches(unread, deployment, "B's watch opened before it held the note converges");
    stopUnread();

    stage = "pages";
    const titles = `${run}-titles`;
    for (let n = 0; n < 4; n += 1)
      await hosted.mutation(seedTitle, { run: titles, n, title: `t${n}` });
    const listedTitles = (await hosted.query(pagedTitles, {
      run: titles,
      paginationOpts: { numItems: 4, cursor: null },
    })) as Titles;
    const pageOf = (cursor: string | null) => {
      const kept: Kept = { answers: 0, shown: "", reached: () => {} };
      let first = () => {};
      let continued: string | null = null;
      const answered = new Promise<void>((resolve) => (first = resolve));
      const stop = b.watch<Titles>(
        pagedTitles,
        { run: titles, paginationOpts: { numItems: 2, cursor } },
        (page) => {
          kept.answers += 1;
          kept.shown = page.page.map((row) => row.title).join(",");
          continued = page.continueCursor;
          first();
          kept.reached();
        },
      );
      return { kept, stop, answered, continued: () => continued };
    };
    const firstPage = pageOf(null);
    await bounded(firstPage.answered, "B's first page of titles");
    const secondPage = pageOf(firstPage.continued());
    await bounded(secondPage.answered, "B's second page of titles");
    const titled = Object.fromEntries(listedTitles.page.map((row, n) => [n, row._id]));
    await hosted.mutation(editTitle, { id: titled[1], pos: 9, remove: 0, text: "x" });
    await hosted.mutation(editTitle, { id: titled[3], pos: 9, remove: 0, text: "x" });
    await reaches(firstPage.kept, "t0,t1x", "B's first page shows the deployment's edit");
    await reaches(secondPage.kept, "t2,t3x", "B's second page shows the deployment's edit");
    await b.mutation(editTitle, { id: titled[2], pos: 9, remove: 0, text: "y" });
    await reaches(secondPage.kept, "t2y,t3x", "B's second page shows B's own edit");
    const fresh = (
      (await b.query(pagedTitles, {
        run: titles,
        paginationOpts: { numItems: 2, cursor: firstPage.continued() },
      })) as Titles
    ).page
      .map((row) => row.title)
      .join(",");
    firstPage.stop();
    secondPage.stop();

    stage = "refs";
    const many = `${run}-refs`;
    for (let from = 0; from < REFS; from += REFS_STEP)
      await hosted.mutation(seedTitles, { run: many, n: REFS_STEP, title: "r", from });
    await hosted.mutation(seedTitle, { run: `${many}-absent`, n: 0, title: "s" });
    const present = (
      (await hosted.query(pagedTitles, {
        run: many,
        paginationOpts: { numItems: REFS, cursor: null },
      })) as Titles
    ).page.map((row) => row._id);
    const [absent] = (
      (await hosted.query(pagedTitles, {
        run: `${many}-absent`,
        paginationOpts: { numItems: 1, cursor: null },
      })) as Titles
    ).page.map((row) => row._id);
    const holding: Kept = { answers: 0, shown: "", reached: () => {} };
    const stopHolding = b.watch<Titles>(
      pagedTitles,
      { run: many, paginationOpts: { numItems: REFS, cursor: null } },
      (page) => {
        holding.answers += 1;
        holding.shown = `${page.page.length}:${page.page[0]?.title ?? ""}`;
        holding.reached();
      },
    );
    await reaches(holding, `${REFS}:r`, "B holds the referenced titles");
    const refs: Kept = { answers: 0, shown: "", reached: () => {} };
    const stopRefs = b.watch<{ ns: (number | null)[]; shown: { title: string } | null }>(
      refsTitles,
      { ids: present, shown: absent },
      (answer) => {
        refs.answers += 1;
        refs.shown = `${answer.ns.filter((n) => n !== null).length}:${answer.shown?.title ?? ""}`;
        refs.reached();
      },
    );
    await reaches(refs, `${REFS}:s`, "B's refs watch shows the row it read absent");
    await hosted.mutation(editTitle, { id: present[0], pos: 9, remove: 0, text: "x" });
    await reaches(holding, `${REFS}:rx`, "B lands the edit of a referenced title");
    const answeredBefore = refs.answers;
    await hosted.mutation(editTitle, { id: absent, pos: 9, remove: 0, text: "x" });
    await reaches(refs, `${REFS}:sx`, "B's refs watch shows the edit of the row it read absent");
    stopRefs();
    stopHolding();
    const referenced = { answers: { before: answeredBefore, after: refs.answers } };

    const kept = {
      referenced,
      unread: { answers: unread.answers, shown: unread.shown },
      first: { answers: firstPage.kept.answers, shown: firstPage.kept.shown },
      second: { answers: secondPage.kept.answers, shown: secondPage.kept.shown },
      fresh,
    };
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
    const counts = { pages, named, refusals, deployment, shown, read, kept };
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
