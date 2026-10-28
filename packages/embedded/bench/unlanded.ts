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
import type { Watches } from "../../../docs/spec/queries/watches.yaml";
import type { Unlanded } from "../../../docs/spec/storage/ids.md";

const seed = makeFunctionReference<"mutation">("watch:seed");
const window = makeFunctionReference<"query">("watch:window");
const row = makeFunctionReference<"query">("unlanded:row");
const shown = makeFunctionReference<"query">("unlanded:shown");
const stamp = makeFunctionReference<"mutation">("unlanded:stamp");
const blind = makeFunctionReference<"mutation">("unlanded:blind");
const touch = makeFunctionReference<"mutation">("unlanded:touch");
const refuse = makeFunctionReference<"mutation">("unlanded:refuse");

/** How the mutation reaches the row the query showed: `get` by its id, a blind `patch`, its index. */
type Reach = "get" | "patch" | "index";
const REACHES: readonly Reach[] = ["get", "patch", "index"];
/** How the query showed the row: a query call, or a watch the page keeps while it mutates. */
type Shown = "call" | "watch";
const SHOWS: readonly Shown[] = ["call", "watch"];
/** What the query returned: the row itself, or a value its handler built around the row. */
type Returned = "row" | "value";
const RETURNS: readonly Returned[] = ["row", "value"];
/**
 * When the mutation runs: at once, or once the device is idle after the read, so the pages a read
 * that ended held have been let go of, as when a user acts on what a list showed a moment later.
 */
type When = "once" | "idle";
const WHENS: readonly When[] = ["once", "idle"];
/** Every reach, show, return and moment, each on a row of its own. */
const ROWS = REACHES.length * SHOWS.length * RETURNS.length * WHENS.length;
/**
 * Each row is read and rewritten twice: `fresh`, a row the device never held, and `written`, one
 * its own write of the round before settled and let go of.
 */
type Round = "fresh" | "written";
const ROUNDS: readonly Round[] = ["fresh", "written"];
/** What the deployment's frames are delayed by on their way to the device, as over a real network. */
const LAG = 150;
/** How many inserts each leg times: alone, right after an online throw, and offline after one. */
const INSERTS = 8;
/** What a refusal the deployment answered for `unlanded:refuse` reads, as Convex's client's. */
const REFUSED = "[CONVEX M(unlanded:refuse)]";

/** The middle of `values`, in milliseconds to a tenth. */
function median(values: readonly number[]): number {
  const sorted = values.toSorted((a, b) => a - b);
  return Math.round((sorted[Math.floor(sorted.length / 2)] ?? 0) * 10) / 10;
}

/** One insert behind a throw: how long it took, and whether the throw was still unanswered then. */
interface Behind {
  readonly ms: number;
  readonly ahead: boolean;
  readonly refusal: string;
}

/** What `unlanded:row` answers: the row's id, or `undefined` for anything else. */
function decodeId(value: unknown): string | undefined {
  const { _id } = Object(value);
  return typeof _id === "string" ? _id : undefined;
}

/** What `watch:window` answers: each row's `n` and body. */
function decodeBodies(value: unknown): Map<number, string> {
  const bodies = new Map<number, string>();
  if (!Array.isArray(value)) return bodies;
  for (const each of value) {
    const { n, body } = Object(each);
    if (typeof n === "number" && typeof body === "string") bodies.set(n, body);
  }
  return bodies;
}

/** One trial: what the query call answered, and the mutation's refusal, if any. */
interface Trial {
  readonly round: Round;
  readonly n: number;
  readonly reach: Reach;
  readonly by: Shown;
  readonly returned: Returned;
  readonly when: When;
  readonly shown: boolean;
  readonly refusal?: string;
}

/**
 * The `unlanded` product check: what a query showed, a mutation sees (AGENTS.md Principle 1,
 * {@link Watches} and {@link Unlanded}). One device, on the addon in this process or a
 * browser (`--host browser`), replicating with the private backend `run.ts --venue backend`
 * deployed the bench's application to through a `Hop` that delays the deployment's frames by
 * `LAG`, holds no watch. The deployment seeds `ROWS` rows. In each of two rounds, for each row,
 * the device reloads online (a Node device closes its client and opens another on the same
 * store), reads the row by a query call or by a watch it keeps, of `unlanded:row` (the row itself)
 * or `unlanded:shown` (a value built around it, which discloses no row), and at once runs
 * a replicated mutation that reaches the row the read showed: by `ctx.db.get` of its id
 * (`stamp`), a blind `ctx.db.patch` (`blind`), or its index (`touch`), at once or once the device
 * is idle after the read. The `fresh` round's rows
 * were never on the device; the `written` round's were rewritten by the device in the round before,
 * settled and let go of. Each mutation must run as Convex runs it, refusing nothing, and the
 * deployment must hold every last rewrite once the device is idle.
 *
 * Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.unlanded.json` and exits 1 when red.
 */
export class UnlandedCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: { name: string; built: string } | undefined,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const host = this.browser?.name ?? "node";
    const verdict = new Verdict(out, scale, "unlanded", this.browser?.name);
    let stage = "seed";
    const guard = setTimeout(
      () => verdict.fail(`the unlanded check stalled past its guard at ${stage}`),
      guardMs,
    );
    const settles = <T>(waited: Promise<T>, what: string): Promise<T> =>
      Promise.race([
        waited,
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error(`${what} did not settle`)), settleMs),
        ),
      ]);
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: ROWS, bytes: 16 });

    const at = join(stores, `unlanded-${run}`);
    const hop = new Hop(new URL(url), LAG);
    const via = await hop.open();
    const browsing =
      this.browser === undefined
        ? undefined
        : new BrowserReplica(this.browser.name, at, this.browser.built, via, 1);
    let device: ReplicaPort = browsing ?? new Replica(join(at, "store.db"), via);
    stage = "open";
    await device.open(true);
    await settles(device.idle(), "the first idle");

    const trials: Trial[] = [];
    for (const [round, n] of ROUNDS.flatMap((round) =>
      Array.from({ length: ROWS }, (_, n) => [round, n] as const),
    )) {
      const reach = REACHES[n % REACHES.length] ?? "get";
      const by = SHOWS[Math.floor(n / REACHES.length) % SHOWS.length] ?? "call";
      const returned =
        RETURNS[Math.floor(n / (REACHES.length * SHOWS.length)) % RETURNS.length] ?? "row";
      const when =
        WHENS[Math.floor(n / (REACHES.length * SHOWS.length * RETURNS.length)) % WHENS.length] ??
        "once";
      const query = returned === "row" ? row : shown;
      if (round === "written" && n === 0) {
        stage = "the fresh round settling";
        await settles(device.idle(), "the fresh round");
      }
      stage = `${round} ${n} reload`;
      if (browsing === undefined) {
        await device.close();
        device = new Replica(join(at, "store.db"), via);
        await device.open(true);
      } else {
        const refusal = await settles(browsing.reload(), "the reload");
        if (refusal !== undefined) throw new Error(`the reload was refused: ${refusal}`);
      }
      stage = `${round} ${n} ${by}`;
      let stop = () => {};
      const answered =
        by === "call"
          ? device.query(query, { run, n })
          : new Promise<unknown>((resolve) => {
              stop = device.watch(query, { run, n }, (answer) => {
                if (answer !== null) resolve(answer);
              });
            });
      const id = decodeId(await settles(answered, "the query"));
      if (when === "idle") await settles(device.idle(), "idle after the read");
      stage = `${round} ${n} ${reach}`;
      let refusal: string | undefined;
      if (id !== undefined) {
        const body = `${run}:${round}:${n}`;
        const write =
          reach === "get"
            ? device.mutation(stamp, { id, body })
            : reach === "patch"
              ? device.mutation(blind, { id, body })
              : device.mutation(touch, { run, n, body });
        refusal = await settles(write, "the mutation").then(
          () => undefined,
          (error: unknown) => String(error).slice(0, 300),
        );
      }
      stop();
      const trial: Trial = {
        round,
        n,
        reach,
        by,
        returned,
        when,
        shown: id !== undefined,
        ...(refusal === undefined ? {} : { refusal }),
      };
      trials.push(trial);
      console.error(`unlanded: ${host} ${JSON.stringify(trial)}`);
    }

    // Inserts alone, then each right after a call whose device run throws online, then each
    // offline once that call was sent: no insert waits for the deployment's answer to the throw.
    stage = "inserts alone";
    await settles(device.idle(), "idle before the inserts");
    const extra = `${run}+`;
    const insert = async (n: number): Promise<number> => {
      const begun = performance.now();
      await settles(device.mutation(seed, { run: extra, count: 1, bytes: 16, from: n }), "insert");
      return performance.now() - begun;
    };
    const alone: number[] = [];
    for (let k = 0; k < INSERTS; k += 1) alone.push(await insert(k));
    const throwing = (n: number) => {
      let answered = false;
      const refusal = device.mutation(refuse, { run, n }).then(
        () => "answered no refusal",
        (error: unknown) => String(error).slice(0, 300),
      );
      void refusal.finally(() => (answered = true));
      return { refusal, answered: () => answered };
    };
    stage = "inserts behind a throw";
    const online: Behind[] = [];
    for (let k = 0; k < INSERTS; k += 1) {
      const thrown = throwing(k);
      const ms = await insert(INSERTS + k);
      const ahead = !thrown.answered();
      online.push({ ms, ahead, refusal: await settles(thrown.refusal, "the throw") });
    }
    stage = "inserts offline behind a sent throw";
    const offline: Behind[] = [];
    for (let k = 0; k < INSERTS; k += 1) {
      await settles(device.idle(), "idle before the throw");
      const sent = hop.sends();
      const thrown = throwing(INSERTS + k);
      await settles(sent, "the throw's send");
      hop.cut();
      if (browsing !== undefined) await settles(browsing.network(false), "going offline");
      else if (device instanceof Replica) {
        await device.online(false);
        await settles(
          device.replication((state) => state.status !== "online"),
          "leaving online",
        );
      }
      const ms = await insert(2 * INSERTS + k);
      const ahead = !thrown.answered();
      hop.raise();
      if (browsing !== undefined) await settles(browsing.network(true), "going online");
      else if (device instanceof Replica) await device.online(true);
      offline.push({ ms, ahead, refusal: await settles(thrown.refusal, "the sent throw") });
    }
    stage = "idle";
    await settles(device.idle(), "the last idle");
    const bodies = decodeBodies(await hosted.query(window, { run, lo: 0, hi: ROWS }));
    const inserted = decodeBodies(
      await hosted.query(window, { run: extra, lo: 0, hi: 3 * INSERTS }),
    ).size;
    await device.destroy();
    hop.close();
    clearTimeout(guard);

    const failures: string[] = [];
    const counts: Record<
      string,
      { trials: number; unshown: number; refused: number; lost: number }
    > = {};
    const kinds = ROUNDS.flatMap((round) =>
      WHENS.flatMap((when) =>
        RETURNS.flatMap((returned) =>
          SHOWS.flatMap((by) =>
            REACHES.map((reach) => [round, when, returned, by, reach] as const),
          ),
        ),
      ),
    );
    for (const [round, when, returned, by, reach] of kinds) {
      const ran = trials.filter(
        (trial) =>
          trial.round === round &&
          trial.when === when &&
          trial.returned === returned &&
          trial.reach === reach &&
          trial.by === by,
      );
      const tally = {
        trials: ran.length,
        unshown: ran.filter((trial) => !trial.shown).length,
        refused: ran.filter((trial) => trial.refusal !== undefined).length,
        lost:
          round === "written"
            ? ran.filter((trial) => bodies.get(trial.n) !== `${run}:${round}:${trial.n}`).length
            : 0,
      };
      const kind = `${round} ${when} ${returned} ${by} ${reach}`;
      counts[kind] = tally;
      const of = `of ${tally.trials} ${kind}`;
      if (tally.unshown > 0) failures.push(`${tally.unshown} ${of} queries did not show the row`);
      if (tally.refused > 0) failures.push(`${tally.refused} ${of} mutations were refused`);
      if (tally.lost > 0) failures.push(`${tally.lost} ${of} rewrites are not on the deployment`);
    }
    const legs = { online, offline };
    for (const [leg, behind] of Object.entries(legs)) {
      const waited = behind.filter((each) => !each.ahead).length;
      if (waited > 0)
        failures.push(`${waited} of ${behind.length} ${leg} inserts waited for the throw ahead`);
      const unlike = behind.filter((each) => !each.refusal.includes(REFUSED)).length;
      if (unlike > 0)
        failures.push(`${unlike} of ${behind.length} ${leg} throws did not read ${REFUSED}`);
    }
    if (inserted !== 3 * INSERTS)
      failures.push(`the deployment holds ${inserted} of ${3 * INSERTS} inserts`);
    const latency = {
      alone: median(alone),
      online: median(online.map((each) => each.ms)),
      offline: median(offline.map((each) => each.ms)),
    };
    const refused = trials.filter((trial) => trial.refusal !== undefined).length;
    console.error(`unlanded: ${host} refused ${refused} of ${trials.length} mutations`);
    console.error(
      `unlanded: ${host} insert p50 ${latency.alone} ms alone, ${latency.online} ms behind an online throw, ${latency.offline} ms offline behind a sent throw; deployment holds ${inserted} of ${3 * INSERTS}`,
    );
    for (const failure of failures) console.error(`unlanded: ${failure}`);
    console.error(`unlanded: ${host} ${JSON.stringify(counts)}`);
    const measured: Row = {
      browser: host,
      scale,
      subject: "embedded",
      workload: "unlanded",
      phase: "once",
      ops: trials.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: host,
      rows: [measured],
      scale,
      refused,
      latency,
      legs,
      inserted,
      counts,
      trials,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.unlanded.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
