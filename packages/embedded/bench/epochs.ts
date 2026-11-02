import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { chmod } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import { record, text } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { FOREIGN } from "./linear/tamper";
import { ResetCheck } from "./reset";
import type { Setting } from "./search";
import type { Mismatch } from "../../../docs/spec/queries/watches.yaml";
import type { Waiting } from "../../../docs/spec/sync/replication.yaml";
import type { Carried, Epoch, Pushed } from "../../../docs/spec/sync/reset.md";

const insertIssues = makeFunctionReference<"mutation">("local/linear:insertIssues");
const issue = makeFunctionReference<"query">("local/linear:get");
const sleeper = makeFunctionReference<"action">("local/linear:sleeper");
const seed = makeFunctionReference<"mutation">("resets:seed");
const rows = makeFunctionReference<"query">("resets:rows");
const create = makeFunctionReference<"mutation">("papers:create");
const page = makeFunctionReference<"query">("papers:page");
const mark = makeFunctionReference<"mutation">("sequencer:mark");

const MISMATCH = "EMBEDDED_PROTOCOL_MISMATCH";
const ENDED = "EMBEDDED_STORE_ENDED";
/** How long the device-only action the reopen waits for sleeps: the calls made meanwhile cross it. */
const SLEEP_MS = 3000;

type Kinds = { run: string; text: string };

/**
 * The `epochs` product check: {@link Epoch} and {@link Mismatch}, Principles 5 and 8, on Node
 * devices against the private backend.
 *
 * 1. `rotated`: a device holding a device-only row and a replicated row opens again with two held
 *    watches (one paginated) and meets an identity answer naming another wire contract and an
 *    epoch it never read, as a deployment rolled to another build answers (`tamper.ts`,
 *    `rotated`; a running session reads its identity once, so the store opens again): replication reads
 *    `error` `EMBEDDED_PROTOCOL_MISMATCH`, each watch answers the store, never that error
 *    ({@link Waiting}), and the store keeps both rows; disarmed, the device goes online and idle
 *    with them.
 * 2. `carried`: the deployment's state is reset while the device is offline, and the device comes
 *    online while a device-only action it runs sleeps, so its reopen waits for it: every replicated
 *    mutation, query call and mutation of the deployment's it makes meanwhile answers, none
 *    `EMBEDDED_STORE_ENDED`, and every replicated write lands once.
 * 3. `pushed`: a fresh device's first write is sent on a socket that dies with it (`pushes`), the
 *    state is reset meanwhile, and the device's session sends that push again on its next
 *    connection, before it reads the moved epoch: the deployment refuses it
 *    `EMBEDDED_PROTOCOL_MISMATCH` (counted in the function log), and the write lands once, replayed
 *    from the reopened store's outbox; no push that writes leaves the device naming no epoch
 *    ({@link Pushed}, `tamper.ts`, `unnamed`).
 * 4. `closed`: the device's host closes the store while its epoch reopen waits on a device-only
 *    action, a mutation of the deployment's unanswered on the dropped socket: the close answers,
 *    and the mutation answers a refusal ({@link Carried}). A running session reads its identity
 *    once, so a replicated write made offline is what learns the moved epoch: its push is refused,
 *    and the identity read again names the epoch; the close goes once the device has taken it in.
 * 5. `failed`: the reopen cannot empty the store (its directory read-only): every call made after
 *    answers `EMBEDDED_STORE_ENDED` rather than waiting for a reopen that will not come.
 */
export class EpochsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(
        `epochs: stalled past its guard at ${stage}, after ${JSON.stringify(failures)}`,
      );
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const device = (name: string, speaks?: "rotated") =>
      new Replica(
        join(stores, `epochs-${run}`, `${name}.db`),
        url,
        speaks === undefined ? {} : { speaks },
      );
    const code = (error: unknown): string =>
      error instanceof EmbeddedError
        ? error.code
        : (text(record(record(error)?.data)?.code) ?? String(error));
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

    let a = device("a");
    await a.open(true);
    await bounded(
      "device A to come online",
      a.idle().then(() => true),
    );

    stage = "rotated";
    const [kept] = (await a.mutation(insertIssues, {
      rows: [
        {
          key: `epochs-${run}`,
          team: "t",
          state: "s",
          assignee: "a",
          priority: 1,
          sortOrder: 1,
          title: "kept",
          description: "",
          createdAt: 0,
          updatedAt: 0,
        },
      ],
    })) as string[];
    await a.mutation(seed, { run, n: 0, text: "kept" });
    const paper = String(await hosted.mutation(create, { run }));
    await bounded(
      "device A to settle its writes",
      a.idle().then(() => true),
    );
    // A running session reads its identity once: the store opens again to read the rotated answer.
    await a.close();
    a = device("a", "rotated");
    await a.open(true);
    const errors = { rows: [] as string[], page: [] as string[] };
    const answered = { rows: -1, page: false };
    let watched = (): void => {};
    a.watch(
      rows,
      { run },
      (answer) => {
        answered.rows = (answer as Kinds[]).length;
        watched();
      },
      (error) => errors.rows.push(code(error)),
    );
    a.watch(
      page,
      { paper, paginationOpts: { numItems: 10, cursor: null } },
      () => {
        answered.page = true;
        watched();
      },
      (error) => errors.page.push(code(error)),
    );
    await bounded(
      "replication to read error",
      a.replication((state) => state.status === "error").then(() => true),
    );
    const replicationCode = text(record(record(record(a.state())?.replication)?.error)?.code);
    await bounded(
      "each watch to answer the store",
      new Promise<true>((resolve) => {
        watched = () => {
          if (answered.rows >= 0 && answered.page) resolve(true);
        };
        watched();
      }),
    );
    const mismatched = await a.query(issue, { id: kept }).then(
      () => "answered",
      (error: unknown) => code(error),
    );
    const rotated = {
      replication: replicationCode,
      watches: { ...errors },
      answered: { ...answered },
      mismatched,
      local: false,
      replicated: 0,
    };
    await a.speaks(null);
    await a.online(false);
    await a.online(true);
    await bounded(
      "device A to come online again",
      a.idle().then(() => true),
    );
    rotated.local = (await a.query(issue, { id: kept })) !== null;
    rotated.replicated = ((await a.query(rows, { run })) as Kinds[]).length;
    if (replicationCode !== MISMATCH)
      failures.push(`${stage}: replication read ${replicationCode}, not ${MISMATCH}`);
    if (mismatched !== "answered")
      failures.push(`${stage}: a device-only query answered ${mismatched} during the mismatch`);
    if (!rotated.local) failures.push(`${stage}: the store lost its device-only row`);
    if (rotated.replicated !== 1)
      failures.push(`${stage}: the store holds ${rotated.replicated} replicated rows, not 1`);
    if (errors.rows.length > 0 || errors.page.length > 0)
      failures.push(`${stage}: the watches answered ${JSON.stringify(errors)}`);

    stage = "carried";
    const b = device("b");
    await a.online(false);
    let reset = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    await b.open(true);
    await bounded(
      "the reset to end",
      reset.then(() => true),
    );
    const carriedRun = `${run}:carried`;
    const slept = a.action(sleeper, { ms: SLEEP_MS });
    let asleep = true;
    void slept.finally(() => (asleep = false));
    await a.online(true);
    const refused: string[] = [];
    let written = 0;
    while (asleep) {
      const n = written;
      written += 1;
      const answered = await Promise.allSettled([
        a.mutation(seed, { run: carriedRun, n, text: `carried ${n}` }),
        a.mutation(mark, {}),
        a.query(rows, { run: carriedRun }),
      ]);
      for (const answer of answered)
        if (answer.status === "rejected") refused.push(code(answer.reason));
    }
    await slept;
    await bounded(
      "device A to settle after the reopen",
      a.idle().then(() => true),
    );
    const landed = (await hosted.query(rows, { run: carriedRun })) as Kinds[];
    const carried = { written, refused, landed: landed.length };
    if (refused.length > 0) failures.push(`${stage}: calls answered ${JSON.stringify(refused)}`);
    if (landed.length !== written)
      failures.push(`${stage}: ${landed.length} of ${written} writes landed`);

    stage = "pushed";
    const pushedSince = Date.now() / 1000;
    const c = device("c");
    await c.open(true);
    await bounded(
      "device C to come online",
      c.idle().then(() => true),
    );
    await c.tamper("pushes");
    const pushedRun = `${run}:pushed`;
    await c.mutation(seed, { run: pushedRun, n: 0, text: "once" });
    await bounded(
      "device C to send its push",
      new Promise<true>((resolve) => {
        const check = async () => {
          if ((await c.tamper("pushes")) > 0) resolve(true);
          else setTimeout(() => void check(), 10);
        };
        void check();
      }),
    );
    await c.online(false);
    const named = await c.tamper("unnamed");
    reset = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    await bounded(
      "the second reset to end",
      reset.then(() => true),
    );
    await c.online(true);
    await bounded(
      "device C to settle after the reopen",
      c.idle().then(() => true),
    );
    const landedPushed = ((await hosted.query(rows, { run: pushedRun })) as Kinds[]).length;
    const unnamed = (await c.tamper(null)) - named;
    const pushed = {
      landed: landedPushed,
      unnamed,
      refused:
        out === undefined
          ? 0
          : await EpochsCheck.refused(`${out}.backend.functions.jsonl`, pushedSince, hosted),
    };
    if (landedPushed !== 1)
      failures.push(`${stage}: the write landed ${landedPushed} times, not once`);
    if (unnamed > 0) failures.push(`${stage}: ${unnamed} writing pushes named no epoch`);
    if (pushed.refused < 1)
      failures.push(
        `${stage}: no push of the earlier epoch was refused: it ran on the reset state`,
      );

    stage = "closed";
    const d = new Replica(join(stores, `epochs-${run}`, "d.db"), url);
    await d.open(true);
    await bounded(
      "device D to come online",
      d.idle().then(() => true),
    );
    await d.online(false);
    reset = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    await bounded(
      "the third reset to end",
      reset.then(() => true),
    );
    // The deployment's mutation goes on the session's first socket, which drops it, so the epoch
    // reopen finds it unanswered and carries it.
    await d.tamper({ mutation: "sequencer:mark" });
    const marked = d.mutation(mark, {}).then(
      () => "answered",
      (error: unknown) => code(error),
    );
    const sleeping = d.action(sleeper, { ms: SLEEP_MS }).catch(() => undefined);
    const seeded = d
      .mutation(seed, { run: `${run}:closed`, n: 0, text: "closed" })
      .catch(() => undefined);
    await d.online(true);
    // The close reaches the core behind the identity answer naming the moved epoch, while the
    // reopen waits on the action.
    let taking = true;
    await bounded(
      "device D to send the deployment's mutation and take in the moved epoch",
      new Promise<true>((resolve) => {
        const check = async () => {
          if ((await d.tamper({ mutation: "sequencer:mark" })) > 1) resolve(true);
          else if (taking) setTimeout(() => void check(), 10);
        };
        void check();
      }),
    );
    taking = false;
    const closedD = await bounded(
      "device D to close while its reopen waits on the action",
      d.close().then(() => true),
    );
    const closed = {
      closed: closedD === true,
      mutation: await bounded("the deployment's mutation to settle", marked),
    };
    await Promise.all([sleeping, seeded]);
    if (closed.mutation === "answered")
      failures.push(`${stage}: the deployment's mutation answered after the store closed`);

    stage = "failed";
    const directory = join(stores, `epochs-${run}-failed`);
    const f = new Replica(join(directory, "f.db"), url);
    await f.open(true);
    await bounded(
      "device F to come online",
      f.idle().then(() => true),
    );
    await f.online(false);
    reset = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    await bounded(
      "the fourth reset to end",
      reset.then(() => true),
    );
    // A directory the store cannot remove its files from fails the reopen's emptying.
    await chmod(directory, 0o555);
    await f.online(true);
    const failedRun = `${run}:failed`;
    const answers: string[] = [];
    let ended = 0;
    for (let n = 0; ended < 2 && n < 200; n += 1) {
      const answer = await bounded(
        `call ${n} to settle`,
        f.mutation(seed, { run: failedRun, n, text: `failed ${n}` }).then(
          () => "answered",
          (error: unknown) => code(error),
        ),
      );
      if (answer === undefined) break;
      answers.push(answer);
      if (answer === ENDED) ended += 1;
    }
    await chmod(directory, 0o755);
    const failed = { calls: answers.length, ended, answers: [...new Set(answers)] };
    if (ended < 2)
      failures.push(`${stage}: ${ended} calls answered ${ENDED} after the reopen failed`);
    if (ended === 2)
      await bounded(
        "device F to close",
        f.close().then(() => true),
      );

    clearTimeout(guard);
    await Promise.all([a.destroy(), b.destroy(), c.destroy()]);
    await live.close();
    for (const failure of failures) console.error(`epochs: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "epochs",
      phase: "once",
      ops: written,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      rotated,
      carried,
      pushed,
      closed,
      failed,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check epochs: ${JSON.stringify({ ...report, rows: undefined })}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.epochs.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /**
   * How many `embedded:push` calls the function log at `log` holds from `since` that the
   * deployment refused `EMBEDDED_PROTOCOL_MISMATCH`, once a mutation called after them is in it.
   */
  static async refused(log: string, since: number, hosted: ConvexHttpClient): Promise<number> {
    const lines = (): Record<string, unknown>[] =>
      (existsSync(log) ? readFileSync(log, "utf8").split("\n") : []).flatMap((line) => {
        try {
          const event = record(JSON.parse(line));
          return event?.kind === "Completion" && Number(event.timestamp) >= since ? [event] : [];
        } catch {
          return [];
        }
      });
    const marks = () => lines().filter((event) => event.identifier === "sequencer:mark").length;
    const before = marks();
    await hosted.mutation(mark, {});
    // The backend writes its function log in batches a directory watch may coalesce with the
    // read before it, so the log is read again until the mark is in it.
    while (marks() <= before) await new Promise((resolve) => setTimeout(resolve, 50));
    return lines().filter(
      (event) =>
        event.identifier === "embedded:push" && (text(event.error) ?? "").includes(MISMATCH),
    ).length;
  }
}
