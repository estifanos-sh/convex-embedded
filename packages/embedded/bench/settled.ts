import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica, type ReplicaPort } from "./linear/replica";
import { Hop } from "./reload";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Archive } from "../../../docs/spec/mutations/revisions.yaml";
import type { Ids } from "../../../docs/spec/storage/ids.md";

const seed = makeFunctionReference<"mutation">("settled:seed");
const create = makeFunctionReference<"mutation">("settled:create");
const approve = makeFunctionReference<"mutation">("settled:approve");
const note = makeFunctionReference<"mutation">("settled:note");
const parents = makeFunctionReference<"query">("settled:shown");
const rows = makeFunctionReference<"query">("settled:parents");
const one = makeFunctionReference<"query">("settled:one");
const notes = makeFunctionReference<"query">("settled:notes");
const publish = makeFunctionReference<"mutation">("settled:publish");
const unpublish = makeFunctionReference<"mutation">("settled:unpublish");
const feed = makeFunctionReference<"query">("settled:feed");

/**
 * What the deployment's frames are delayed by on their way to the device, so the pages that carry
 * a settled write back trail its settlement by round trips, as they do over a real network.
 */
const LAG = 150;

/** The rows the device holds, each approved in a round of its own. */
const ROWS = 8;
/** The rows the deployment writes; the device inserts the rest, online, each settling. */
const SEEDED = 4;

type Parent = { _id: string; n: number; status: string };

function decodeParents(value: unknown): Parent[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.map((row: unknown) => {
    const { _id, n, status } = Object(row);
    return {
      _id: typeof _id === "string" ? _id : "",
      n: typeof n === "number" ? n : -1,
      status: typeof status === "string" ? status : "",
    };
  });
}

/** What a round read of row `n` after its reopen: its status, or `missing` when no answer held it. */
type Seen = "approved" | "pending" | "missing";

/**
 * A device whose page ends and loads again as a browser's reload ends it: a browser tab reloads;
 * a Node device closes its client and opens another on the same store.
 */
class Reloading {
  private replica: ReplicaPort | undefined;
  private readonly hop: Hop;
  private browsing: BrowserReplica | undefined;
  private via: string | undefined;

  constructor(
    private readonly url: string,
    private readonly at: string,
    private readonly browser: { name: string; built: string } | undefined,
    /** What the page renders as it loads: a watch it keeps while it stays. */
    private readonly render: (replica: ReplicaPort) => void,
  ) {
    this.hop = new Hop(new URL(url), LAG);
  }

  get device(): ReplicaPort {
    if (this.replica === undefined) throw new Error("the device is not open");
    return this.replica;
  }

  async open(): Promise<void> {
    const via = await this.hop.open();
    this.via = via;
    if (this.browser === undefined) {
      this.replica = new Replica(join(this.at, "store.db"), via);
    } else {
      this.browsing = new BrowserReplica(this.browser.name, this.at, this.browser.built, via, 1);
      this.replica = this.browsing;
    }
    await this.replica.open(true);
    this.render(this.replica);
  }

  /** Ends the page and loads it again, with the deployment reachable when `online`. */
  async reload(online: boolean): Promise<void> {
    if (online) this.hop.raise();
    else this.hop.cut();
    if (this.browsing !== undefined) {
      const refusal = await this.browsing.reload();
      if (refusal !== undefined) throw new Error(`the reload was refused: ${refusal}`);
      this.render(this.browsing);
      return;
    }
    const replica = this.replica;
    if (replica === undefined) throw new Error("the device is not open");
    await replica.close();
    const reopened = new Replica(join(this.at, "store.db"), this.via ?? this.url);
    this.replica = reopened;
    await reopened.open(true);
    this.render(reopened);
  }

  cut(): void {
    this.hop.cut();
  }

  raise(): void {
    this.hop.raise();
  }

  async close(): Promise<void> {
    await this.replica?.destroy();
    this.hop.close();
  }
}

/**
 * The `settled` product check, {@link Archive} and {@link Ids}. One device, on the addon in this
 * process or a browser (`--host browser`), replicating with the private backend `run.ts --venue
 * backend` deployed the bench's application to
 * (`linear/convex/settled.ts`) through a `Hop` the check cuts and raises.
 *
 * 1. `reload`: the deployment seeds `ROWS` pending parents, which the device holds by a watch.
 *    For each row, online, the device approves it and its write settles; the page then ends at
 *    once, while the pages that carry the row back may still be in flight, and loads again
 *    online. The watch's first whole answer, a call with the deployment cut after a second
 *    reload offline, and the answer after a third reload online must each show the row approved,
 *    and the deployment must hold it approved.
 * 2. `child`: offline, the device creates a parent, approves it and writes a note naming it by
 *    the id the create answered; the page reloads offline, and the notes on that parent must
 *    list the note; online again, the deployment must hold the note, naming the parent.
 *
 * Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.settled.json` and exits 1 when red.
 */
export class SettledCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: { name: string; built: string } | undefined,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const host = this.browser?.name ?? "node";
    const verdict = new Verdict(out, scale, "settled", this.browser?.name);
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the settled check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const settles = async <T>(waited: Promise<T>, what: string): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([waited, late]);
      clearTimeout(timer);
      if (answer === undefined) failures.push(`${stage}: ${what} within ${settleMs} ms`);
      return answer;
    };
    await hosted.mutation(seed, { run, count: SEEDED });
    const device = new Reloading(url, join(stores, `settled-${run}`), this.browser, (replica) => {
      replica.watch(parents, { run }, () => {});
      replica.watch(rows, { run }, () => {});
      replica.watch(feed, { run }, () => {});
    });
    await device.open();
    const whole = (rows: unknown) => (decodeParents(rows)?.length ?? 0) === ROWS;
    const status = (rows: unknown, n: number): Seen =>
      decodeParents(rows)?.find((row) => row.n === n)?.status === "approved"
        ? "approved"
        : decodeParents(rows)?.some((row) => row.n === n)
          ? "pending"
          : "missing";
    stage = "created";
    for (let n = SEEDED; n < ROWS; n += 1) {
      await device.device.mutation(create, { run, n });
      await settles(
        device.device.idle().then(() => true),
        "the create to settle",
      );
    }
    stage = "held";
    await settles(device.device.until(parents, { run }, whole), "the parents held");
    await settles(
      device.device.idle().then(() => true),
      "idle",
    );

    const ids = (decodeParents(await hosted.query(parents, { run })) ?? []).map((row) => row._id);
    if (device.device instanceof Replica) {
      let at = 0;
      for (const id of ids) if (await device.device.holds("parents", id)) at += 1;
      console.log(`settled ${host}: the parents held start with ${at} of ${ids.length} rows held`);
    }
    const trace: string[] = [];
    const holding = async (at: string) => {
      const replica = device.device;
      if (!(replica instanceof Replica)) return;
      const held = [];
      for (const [n, id] of ids.entries()) if (await replica.holds("parents", id)) held.push(n);
      trace.push(`${at}: ${held.join(",")}`);
    };
    // The application approves a row its page renders, which a browser's store holds once its
    // page landed; a Node device is read until its store holds every row.
    const landed = async () => {
      const replica = device.device;
      if (!(replica instanceof Replica)) return;
      for (let tries = 0; tries < 200; tries += 1) {
        let all = true;
        for (const id of ids) all &&= await replica.holds("parents", id);
        if (all) return;
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      failures.push(`${stage}: the store never held every row`);
    };
    const counts = { online: 0, offline: 0, healed: 0, hosted: 0 };
    const rounds: { n: number; online: Seen; offline: Seen; healed: Seen; hosted: Seen }[] = [];
    for (let n = 0; n < ROWS; n += 1) {
      stage = `reload ${n} approve`;
      await landed();
      await holding(`${n} before`);
      const write = device.device.mutation(approve, { run, n });
      // The application opens the row's detail as the write leaves, before it settles.
      device.device.watch(one, { run, n }, () => {});
      const refused = await write.then(
        () => undefined,
        (error: unknown) => String(error).slice(0, 200),
      );
      if (refused !== undefined) {
        const held = decodeParents(await device.device.query(parents, { run })) ?? [];
        failures.push(
          `${stage}: the write was refused: ${refused}; the device then held ${held.map((row) => `${row.n}:${row.status}`).join(",")}`,
        );
      }
      await settles(
        device.device.idle().then(() => true),
        "the approval to settle",
      );
      stage = `reload ${n} online`;
      await device.reload(true);
      const online = status(
        await settles(device.device.until(parents, { run }, whole), "the first answer"),
        n,
      );
      const detail = await settles(
        device.device.until(one, { run, n }, (row) => row !== null && row !== undefined),
        "the detail",
      );
      if (status([detail], n) !== "approved")
        failures.push(`reload ${n} online: the detail read ${JSON.stringify(detail)}`);
      await holding(`${n} online`);
      stage = `reload ${n} offline`;
      await device.reload(false);
      const offline = status(await device.device.query(parents, { run }), n);
      await holding(`${n} offline`);
      stage = `reload ${n} healed`;
      await device.reload(true);
      const healed = status(
        await settles(device.device.until(parents, { run }, whole), "the healed answer"),
        n,
      );
      await settles(
        device.device.idle().then(() => true),
        "idle once healed",
      );
      const there = status(await hosted.query(parents, { run }), n);
      rounds.push({ n, online, offline, healed, hosted: there });
      if (online === "approved") counts.online += 1;
      if (offline === "approved") counts.offline += 1;
      if (healed === "approved") counts.healed += 1;
      if (there === "approved") counts.hosted += 1;
    }
    for (const round of rounds)
      if (Object.values(round).some((seen) => seen === "pending" || seen === "missing"))
        failures.push(`reload: row ${round.n} read ${JSON.stringify(round)}`);

    // `minted`: a parent created, approved and noted offline; `held`: one created and approved
    // online, its notes held by a watch, then noted offline. Each read after an offline reload.
    const listed = (rows: unknown) => (Array.isArray(rows) ? rows.length : -1);
    const first = async (parent: string, keep = false) => {
      if (keep) device.device.watch(notes, { parent }, () => {});
      return listed(
        await settles(
          device.device.until(notes, { parent }, () => true),
          "the notes",
        ),
      );
    };
    const children: Record<string, { before: number; after: number; hosted: number }> = {};
    for (const [at, kind] of (["minted", "held"] as const).entries()) {
      const n = ROWS + at;
      stage = `child ${kind}`;
      if (kind === "minted") {
        device.cut();
        await device.reload(false);
      }
      let parent = String(await device.device.mutation(create, { run, n }));
      await device.device.mutation(approve, { run, n });
      if (kind === "held") {
        await settles(
          device.device.idle().then(() => true),
          "the parent to settle",
        );
        // The application reaches the parent from a list, which names it by its hosted id.
        parent =
          (decodeParents(await hosted.query(parents, { run })) ?? []).find((row) => row.n === n)
            ?._id ?? parent;
        await first(parent, true);
        device.cut();
      }
      await device.device.mutation(note, { parent, body: kind });
      const before = await first(parent);
      await device.reload(false);
      const after = await first(parent);
      const parentAfter = status(await device.device.query(parents, { run }), n);
      if (before !== 1 || after !== 1 || parentAfter !== "approved")
        failures.push(
          `${stage}: the notes on ${parent} listed ${before} before the reload and ${after} after it; the parent read ${parentAfter}`,
        );
      device.raise();
      await device.reload(true);
      await settles(
        device.device.idle().then(() => true),
        "the child to settle",
      );
      const hostedParent = (decodeParents(await hosted.query(parents, { run })) ?? []).find(
        (row) => row.n === n,
      );
      const hostedNotes =
        hostedParent === undefined
          ? -1
          : listed(await hosted.query(notes, { parent: hostedParent._id }));
      if (hostedParent?.status !== "approved" || hostedNotes !== 1)
        failures.push(
          `${stage}: the deployment holds ${JSON.stringify(hostedParent)} with ${hostedNotes} notes`,
        );
      children[kind] = { before, after, hosted: hostedNotes };
    }

    // `feed`: online the device publishes and takes down a feed, then offline publishes it again
    // and reloads; every read must show what the device last wrote.
    stage = "feed";
    const path = (answer: unknown) => {
      const { path: shown } = Object(answer);
      return typeof shown === "string" ? shown : null;
    };
    const shows = (token: string | null) => (answer: unknown) =>
      path(answer) === (token === null ? null : `/calendar/${token}`);
    const feeds: Record<string, boolean> = {};
    await device.device.mutation(publish, { run, token: `${run}a` });
    feeds.published =
      (await settles(
        device.device.until(feed, { run }, shows(`${run}a`)),
        "the feed published",
      )) !== undefined;
    await settles(
      device.device.idle().then(() => true),
      "the publish to settle",
    );
    await device.device.mutation(unpublish, { run });
    feeds.unpublished =
      (await settles(device.device.until(feed, { run }, shows(null)), "the feed taken down")) !==
      undefined;
    await settles(
      device.device.idle().then(() => true),
      "the unpublish to settle",
    );
    device.cut();
    await device.device.mutation(publish, { run, token: `${run}b` });
    feeds.offline = shows(`${run}b`)(await device.device.query(feed, { run }));
    await device.reload(false);
    const reloaded = await settles(
      device.device.until(feed, { run }, () => true),
      "the feed after the reload",
    );
    feeds.reloaded = shows(`${run}b`)(reloaded);
    if (!feeds.reloaded)
      failures.push(`feed: after the offline reload the feed read ${JSON.stringify(reloaded)}`);
    device.raise();
    await device.reload(true);
    await settles(
      device.device.idle().then(() => true),
      "the feed to settle",
    );
    feeds.hosted = shows(`${run}b`)(await hosted.query(feed, { run }));
    // The page takes the feed down and the network drops before that write settles; offline it
    // publishes again and reloads.
    await device.device.mutation(unpublish, { run });
    await settles(device.device.until(feed, { run }, shows(null)), "the feed taken down again");
    device.cut();
    await device.device.mutation(publish, { run, token: `${run}c` });
    await device.reload(false);
    const again = await settles(
      device.device.until(feed, { run }, () => true),
      "the feed after the second reload",
    );
    feeds.unsettled = shows(`${run}c`)(again);
    if (!feeds.unsettled)
      failures.push(
        `feed: after the unsettled take-down and reload the feed read ${JSON.stringify(again)}`,
      );
    device.raise();
    await device.reload(true);
    await settles(
      device.device.idle().then(() => true),
      "the second feed to settle",
    );
    feeds.hostedAgain = shows(`${run}c`)(await hosted.query(feed, { run }));
    for (const [what, held] of Object.entries(feeds))
      if (!held) failures.push(`feed: ${what} read wrong`);
    console.log(`settled ${host}: feed ${JSON.stringify(feeds)}`);

    await device.close();
    clearTimeout(guard);
    for (const failure of failures) console.error(`settled: ${failure}`);
    for (const line of trace) console.error(`settled held ${line}`);
    console.log(
      `settled ${host}: approvals read after a reload online ${counts.online}/${ROWS}, offline ${counts.offline}/${ROWS}, healed ${counts.healed}/${ROWS}, on the deployment ${counts.hosted}/${ROWS}; child notes (before, after the offline reload, hosted) ${JSON.stringify(children)}`,
    );
    const row: Row = {
      browser: host,
      scale,
      subject: "embedded",
      workload: "settled",
      phase: "once",
      ops: ROWS + 3,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: host,
      rows: [row],
      scale,
      rounds,
      counts,
      children,
      feeds,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.settled.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
