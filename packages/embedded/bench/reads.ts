import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Fan, OwnWrites, Upgraded } from "../../../docs/spec/queries/watches.yaml";
import type { Query } from "../../../docs/spec/runtime/limits/transactions.yaml";

const insert = makeFunctionReference<"mutation">("reads:insert");
const bulk = makeFunctionReference<"mutation">("reads:bulk");
const bump = makeFunctionReference<"mutation">("reads:bump");
const shift = makeFunctionReference<"mutation">("reads:shift");
const view = makeFunctionReference<"query">("reads:view");
const all = makeFunctionReference<"query">("reads:all");
const gated = makeFunctionReference<"query">("reads:gated");
const blocked = makeFunctionReference<"query">("reads:blocked");
const listing = makeFunctionReference<"query">("reads:listed");
const heavy = makeFunctionReference<"query">("reads:heavy");

/** The row the `moved` stage's refusal stands on, and the writes it pushes after moving it. */
const BLOCKER = 4;
const STREAM = 6;
/** The rows the `heavy` stage writes, past the documents a page's run of its query may read. */
const BULK = 2_100;
const BATCH = 100;

type Viewed = { _id: string; run: string; detail: string | null } | null;
type Stored = { _id: string; n: number; body: string };
type Answer = { value?: unknown; error?: string; owed?: boolean };

/** Each answer one watch handed, in order, and the waits each new one may end. */
class Answers {
  readonly seen: Answer[] = [];
  stop: () => void = () => {};
  private readonly waits = new Set<() => void>();

  get latest(): Answer | undefined {
    return this.seen.at(-1);
  }

  push(answer: Answer): void {
    this.seen.push(answer);
    for (const wait of this.waits) wait();
  }

  /** Resolves once the latest answer satisfies `settled`. */
  until(settled: (answer: Answer) => boolean): Promise<true> {
    return new Promise<true>((resolve) => {
      const check = () => {
        const latest = this.latest;
        if (latest === undefined || !settled(latest)) return;
        this.waits.delete(check);
        resolve(true);
      };
      this.waits.add(check);
      check();
    });
  }

  /** The answers handed from `from` on that were errors. */
  errors(from: number): number {
    return this.seen.slice(from).filter((answer) => answer.error !== undefined).length;
  }
}

/**
 * The `reads` product check: Principle 1 and {@link Fan} and {@link OwnWrites} (a device's own
 * write reads back at once) and {@link Query} on one device on the addon, its network cut
 * and raised, against the private backend `run.ts --venue backend` deployed the bench's
 * application to (`linear/convex/reads.ts`).
 *
 * 1. `online`: the device writes a head row and its detail and watches `listed`, which returns them
 *    whole so the device holds them ({@link Upgraded}), `view` (an object the handler builds around
 *    the head's `_id`, joined with the detail's body, which returns neither row), `all` (the run's
 *    rows read with no index) and `gated` (refused while the marker row is absent), until each holds
 *    the deployment's answer, `gated` its refusal, and `all` its refusal `limitExceeded` where the
 *    table holds more rows than a page's run may read, as a second run's `heavy` rows make it.
 * 2. `offline`: cut, the device rewrites the detail, inserts a row and the marker. Every held
 *    watch and a query call of the same arguments must answer the device's commit: `view` the new
 *    detail, `all` the new row, `gated` the marker's body.
 * 3. `reload`: the store reopens with the network down; fresh watches of the same arguments
 *    answer the same.
 * 4. `healed`: the network comes back and the writes settle; the watches keep answering the
 *    writes, `all` its refusal where it was refused online, the deployment holds them, and `gated`
 *    hands no refusal after its value.
 * 5. `moved`: online, with `listed` keeping the run's rows on the device, `blocked` holds the
 *    deployment's refusal while row `BLOCKER` exists; the device moves the row out of the range
 *    the query reads. The held watch must answer the move while its push is unanswered, and hand
 *    no refusal after it while the device pushes `STREAM` more writes to the moved row.
 *    `fresh`: a call and a reopened watch after the move answer it, never the earlier refusal.
 * 6. `heavy`: cut, the device writes `BULK` rows; a query reading all of them is refused
 *    `limitExceeded` on the device as a page's run of it is on the deployment, one reading fewer
 *    answers; healed, the deployment's page answers the same refusal.
 *
 * Each expectation that fails is counted and named; waits are bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes `PREFIX.backend.SCALE.reads.json` and
 * exits 1 when red.
 */
export class ReadsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reads");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the reads check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const counts: Record<string, { held: number; stale: number }> = {};
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const path = join(stores, `reads-${run}`, "store.db");
    let device = new Replica(path, url);
    await device.open(true);

    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const landed = await Promise.race([waited.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (landed === undefined)
        failures.push(`${stage}: ${what} within ${settleMs} ms (${device.fault ?? ""})`);
      return landed?.value;
    };
    const expect = (what: string, held: boolean, shown: unknown) => {
      const count = (counts[stage] ??= { held: 0, stale: 0 });
      count.held += 1;
      if (held) return;
      count.stale += 1;
      failures.push(`${stage}: ${what}, answered ${JSON.stringify(shown)?.slice(0, 300)}`);
    };
    const watched = (reference: typeof view, args: Record<string, string | number>) => {
      const answers = new Answers();
      const owed = (answer: Answer) => {
        void device.ahead().then((ahead) => {
          answer.owed = ahead;
        });
        answers.push(answer);
      };
      answers.stop = device.watch(
        reference,
        args,
        (value) => owed({ value }),
        (error) => owed({ error: String(error).slice(0, 300) }),
      );
      return answers;
    };
    const asked = async (reference: typeof view, args: Record<string, string | number>) => {
      try {
        return { value: await device.query(reference, args) } satisfies Answer;
      } catch (error) {
        return { error: String(error).slice(0, 300) } satisfies Answer;
      }
    };
    const detail = (answer: Answer | undefined) => (answer?.value as Viewed)?.detail;
    const holds = (answer: Answer | undefined, n: number) =>
      Array.isArray(answer?.value) && (answer.value as Stored[]).some((row) => row.n === n);
    const limited = (answer: Answer | undefined) =>
      answer?.error?.includes("Too many documents read") === true;

    await bounded("the device to come online", device.idle());

    stage = "online";
    const head = String(await device.mutation(insert, { run, n: 0, body: "head" }));
    await device.mutation(insert, { run, n: 1, body: "old" });
    await bounded("the seed to settle", device.idle());
    let holding = watched(listing, { run });
    await bounded(
      "listed to hold the seed",
      holding.until((answer) => holds(answer, 1)),
    );
    let views = watched(view, { id: head });
    let lists = watched(all, { run });
    let gates = watched(gated, { run });
    await bounded(
      "view to answer",
      views.until((answer) => detail(answer) === "old"),
    );
    await bounded(
      "all to answer",
      lists.until((answer) => holds(answer, 1) || limited(answer)),
    );
    const grown = limited(lists.latest);
    await bounded(
      "gated to be refused",
      gates.until((answer) => answer.error !== undefined),
    );

    stage = "offline";
    device.network.cut();
    await device.mutation(bump, { run, n: 1, body: "new" });
    await device.mutation(insert, { run, n: 3, body: "added" });
    await device.mutation(insert, { run, n: 2, body: "open" });
    const offline = {
      view: await asked(view, { id: head }),
      all: await asked(all, { run }),
      gated: await asked(gated, { run }),
    };
    expect("a view call shows the rewritten detail", detail(offline.view) === "new", offline.view);
    expect("the held view shows it", detail(views.latest) === "new", views.latest);
    expect("an unindexed call shows the inserted row", holds(offline.all, 3), offline.all);
    expect("the held unindexed watch shows it", holds(lists.latest, 3), lists.latest);
    expect("a gated call answers the marker", offline.gated.value === "open", offline.gated);
    expect("the refused gated watch answers it", gates.latest?.value === "open", gates.latest);

    stage = "reload";
    await device.close();
    device = new Replica(path, url, { down: true });
    await device.open(true);
    holding = watched(listing, { run });
    views = watched(view, { id: head });
    lists = watched(all, { run });
    gates = watched(gated, { run });
    await bounded(
      "the reopened watches to answer",
      gates.until(() => true),
    );
    await bounded(
      "view to answer",
      views.until(() => true),
    );
    await bounded(
      "all to answer",
      lists.until(() => true),
    );
    const reloaded = {
      view: await asked(view, { id: head }),
      all: await asked(all, { run }),
      gated: await asked(gated, { run }),
    };
    expect(
      "a view call shows the rewritten detail",
      detail(reloaded.view) === "new",
      reloaded.view,
    );
    expect("the view watch shows it", detail(views.latest) === "new", views.latest);
    expect("an unindexed call shows the inserted row", holds(reloaded.all, 3), reloaded.all);
    expect("the unindexed watch shows it", holds(lists.latest, 3), lists.latest);
    expect("a gated call answers the marker", reloaded.gated.value === "open", reloaded.gated);
    expect("the gated watch answers it", gates.latest?.value === "open", gates.latest);

    stage = "healed";
    const before = gates.seen.length;
    const viewed = views.seen.length;
    device.network.raise();
    await bounded("the writes to settle", device.idle());
    await bounded(
      "gated to answer the marker",
      gates.until((answer) => answer.value === "open"),
    );
    if (grown) await bounded("all to answer its refusal", lists.until(limited));
    const listed = (await hosted.query(all, { run })) as Stored[];
    const healed = {
      view: await asked(view, { id: head }),
      all: await asked(all, { run }),
      gated: await asked(gated, { run }),
    };
    const there = listed.find((row) => row.n === 1);
    expect("the deployment holds the rewritten detail", there?.body === "new", there);
    expect(
      "the deployment holds the inserted row",
      listed.some((row) => row.n === 3),
      listed,
    );
    expect("a view call shows the rewritten detail", detail(healed.view) === "new", healed.view);
    expect("the view watch shows it", detail(views.latest) === "new", views.latest);
    if (grown) {
      expect(
        "an unindexed call is refused as the deployment's page is",
        limited(healed.all),
        healed.all,
      );
      expect("the unindexed watch answers the refusal", limited(lists.latest), lists.latest);
    } else {
      expect("an unindexed call shows the inserted row", holds(healed.all, 3), healed.all);
      expect("the unindexed watch shows it", holds(lists.latest, 3), lists.latest);
    }
    expect("the gated watch answers the marker", gates.latest?.value === "open", gates.latest);
    const refusals = gates.errors(before);
    expect(
      "the gated watch hands no refusal on the heal",
      refusals === 0,
      gates.seen.slice(before),
    );
    const swapped = views.seen.slice(viewed).filter((answer) => detail(answer) !== "new");
    expect("the view watch never swaps back on the heal", swapped.length === 0, swapped);
    for (const answers of [holding, views, lists, gates]) answers.stop();

    stage = "moved";
    const keeps = watched(listing, { run });
    await device.mutation(insert, { run, n: BLOCKER, body: "blocker" });
    await bounded("the blocker to settle", device.idle());
    await bounded(
      "listed to hold the blocker",
      keeps.until((answer) => holds(answer, BLOCKER)),
    );
    const blocks = watched(blocked, { run, n: BLOCKER });
    await bounded(
      "blocked to be refused",
      blocks.until((answer) => answer.error !== undefined),
    );
    const moving = blocks.seen.length;
    await device.mutation(shift, { run, from: BLOCKER, to: BLOCKER + 1 });
    stage = "fresh";
    const called = await asked(blocked, { run, n: BLOCKER });
    const reopened = watched(blocked, { run, n: BLOCKER });
    await bounded(
      "a newly opened blocked watch to answer",
      reopened.until(() => true),
    );
    expect("a fresh blocked call answers the move", called.value === "clear", called);
    expect(
      "a newly opened blocked watch answers the move",
      reopened.latest?.value === "clear",
      reopened.seen,
    );
    stage = "moved";
    await bounded(
      "blocked to answer the move",
      blocks.until((answer) => answer.value === "clear"),
    );
    for (let at = 0; at < STREAM; at += 1)
      await device.mutation(bump, { run, n: BLOCKER + 1, body: `stream ${at}` });
    stage = "fresh";
    const streaming = await asked(blocked, { run, n: BLOCKER });
    expect(
      "a blocked call answers the move while its row's writes stream",
      streaming.value === "clear",
      streaming,
    );
    stage = "moved";
    await bounded("the moves to settle", device.idle());
    const since = blocks.seen.slice(moving);
    const lifted = since.findIndex((answer) => answer.value === "clear");
    expect(
      "the blocked watch answers the move while its push is unanswered",
      since[lifted]?.owed === true,
      since,
    );
    expect(
      "the blocked watch hands no refusal after answering the move",
      lifted >= 0 && since.slice(lifted).every((answer) => answer.error === undefined),
      since,
    );
    blocks.stop();
    reopened.stop();
    keeps.stop();

    stage = "heavy";
    const bulkRun = `${run}:bulk`;
    device.network.cut();
    for (let from = 0; from < BULK; from += BATCH)
      await device.mutation(bulk, { run: bulkRun, from, count: BATCH });
    const over = await asked(heavy, { run: bulkRun, count: BULK });
    const under = await asked(heavy, { run: bulkRun, count: 2_000 });
    expect(
      `a device run reading ${BULK} rows is refused limitExceeded`,
      over.error?.includes("limitExceeded") === true ||
        over.error?.includes("Too many documents read") === true,
      over,
    );
    expect("one reading 2000 answers them", under.value === 2_000, under);
    device.network.raise();
    await bounded("the bulk writes to settle", device.idle());
    const online = watched(heavy, { run: bulkRun, count: BULK });
    await bounded(
      "the deployment to answer the heavy page",
      online.until(() => true),
    );
    expect(
      "the deployment's page refuses it limitExceeded",
      online.latest?.error?.includes("Too many documents read") === true,
      online.latest,
    );
    online.stop();

    await device.destroy();
    clearTimeout(guard);

    for (const failure of failures) console.error(`reads: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "reads",
      phase: "once",
      ops: Object.values(counts).reduce((sum, count) => sum + count.held, 0),
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts,
      grown,
      deviceRefusal: over.error ?? null,
      hostedRefusal: online.latest?.error ?? null,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`reads: ${JSON.stringify(counts)}`);
    if (out !== undefined) {
      const written = `${out}.backend.${scale}.reads.json`;
      mkdirSync(dirname(written), { recursive: true });
      writeFileSync(written, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
