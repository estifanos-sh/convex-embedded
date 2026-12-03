import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { type FunctionReference, getFunctionName, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import { Meter } from "../src/component/meter";
import { Limit } from "../src/lib/limit";
import { LIMITS } from "../src/lib/limits";
import type { Filed } from "../../../docs/spec/fields/lineage.yaml";
import type { Answered } from "../../../docs/spec/sync/push.yaml";
import type { Shown, Unreturned } from "../../../docs/spec/queries/watches.yaml";
import type {
  Guarded,
  Predicted,
  Started,
  Undercounted,
  System,
} from "../../../docs/spec/runtime/limits/transactions.yaml";

const fill = makeFunctionReference<"mutation">("ceilings:fill");
const saves = makeFunctionReference<"mutation">("ceilings:saves");
const ends = makeFunctionReference<"mutation">("ceilings:ends");
const trio = makeFunctionReference<"mutation">("ceilings:trio");
const sorts = makeFunctionReference<"mutation">("ceilings:sorts");
const mixes = makeFunctionReference<"mutation">("ceilings:mixes");
const keeps = makeFunctionReference<"mutation">("ceilings:keeps");
const holds = makeFunctionReference<"query">("ceilings:kept");
const own = makeFunctionReference<"mutation">("ceilings:own");
const owners = makeFunctionReference<"query">("ceilings:owners");
const listed = makeFunctionReference<"query">("kinds:listed");
const seed = makeFunctionReference<"mutation">("nests:seed");
const got = makeFunctionReference<"query">("nests:get");
const list = makeFunctionReference<"query">("nests:list");
const plainSeed = makeFunctionReference<"mutation">("controls:seed");
const plainNests = makeFunctionReference<"mutation">("plain:nests");
const patched = makeFunctionReference<"mutation">("ceilings:patch");
const all = makeFunctionReference<"query">("ceilings:all");
const joined = makeFunctionReference<"query">("ceilings:joined");
const plainFill = makeFunctionReference<"mutation">("controls:fill");
const plainPatch = makeFunctionReference<"mutation">("controls:patch");
const plainAll = makeFunctionReference<"query">("controls:all");
const plainJoined = makeFunctionReference<"query">("controls:joined");

const NESTED = 160;
const SEEDED = 20;
const PAGE = 2;
const PLAIN = 4200;
const PLAIN_SEEDED = 500;
const KINDS = ["rich", "count", "set", "map", "nested", "page"];
const MIXED = 4;
/**
 * `keeps` shapes beside its ceilings, each run at one call and at `SHAPED_CALLS`, under
 * {@link Undercounted}: whether its record writes a view, and for a shape whose excess is
 * measured, what the device adds past the replay's addition, within `within` of it. `parented`'s
 * 15 is a cloud deployment's replay adding a range a call less than the device, measured once (the
 * device 120 over 16 calls, the replay 105, 2026-12-03); in process the replay adds the device's
 * 120 (`bench-core scale parented`).
 */
const SHAPED: Record<string, { views: boolean; excess?: { at: number; within: number } }> = {
  first: { views: true },
  listed: { views: true },
  removed: { views: true },
  caught: { views: false },
  peeked: { views: false },
  owned: { views: false },
  shared: { views: false, excess: { at: 0, within: 0 } },
  parented: { views: false, excess: { at: 15, within: 1 } },
  moved: { views: false, excess: { at: 0, within: 0 } },
};
const SHAPED_CALLS = 16;
/**
 * The `parity` stage's ops, each at `n` and `m`, the most of it plain Convex runs in one
 * transaction: what a replicated op of each completes, online and, for a query, offline too, at
 * least `m` less what {@link PARITY_EPSILON} leaves the handler of its metric.
 */
const PARITY: { op: "inserts" | "patches" | "collect" | "join"; n: number; m: number }[] = [
  { op: "inserts", n: 1600, m: 16_000 },
  { op: "patches", n: 400, m: 4000 },
  { op: "collect", n: 3000, m: 30_000 },
  { op: "join", n: 600, m: 4000 },
];
/**
 * What the replicated run of an op may fall short of plain Convex's, in that op's own unit: the
 * ranges of the loads a push's calls make past the one a plain mutation's module makes and the
 * admission's read (12 for the transport and 5 for the component on a cloud deployment,
 * 2026-11-25), and none for a read whose rows stay under Convex's. Inserts are {@link inserted}.
 */
const PARITY_EPSILON = { patches: 32, collect: 0, join: 32 } as const;

/**
 * {@link Predicted}: the most of `at` inserts of minted ids into `ceilings`, a table no
 * collaborative value names, one replicated record lands: each files no `insertions` row
 * ({@link Filed}), only its `mints` page once a page, in the push's transaction, with the
 * replica's `minters` row the record holds back and exactly-once's admission row and receipt,
 * within what plain Convex's `at` documents written leave them. The record's settle answers each
 * from the value its insert wrote, reading none again ({@link Answered}), and its consecutive
 * counters reach one run of pages, read in one range, so the inserts spend no index range a row.
 */
const inserted = (at: number): number => {
  const once = LIMITS.replayDocumentsWritten + 1;
  const pages = (rows: number) => Math.ceil(rows / LIMITS.mintPage);
  let rows = Math.min(at, LIMITS.documentsWritten - once);
  while (rows + pages(rows) + once > LIMITS.documentsWritten) rows -= 1;
  return rows;
};
const SEEDED_ROWS = 1000;
/** `mixes` of the `deep` field: an item holding `width` items, or `width` holding `width` each. */
const DEEP: [string, number][] = [
  ["deep2", 1],
  ["deep2", 8],
  ["deep3", 1],
  ["deep3", 4],
];

/** What a run of `ceilings:saves` had spent at its handler's end, and what was held past it. */
type Spent = { queries: number; predicted: number };

/** One write's size: rows of `bytes` characters, the last of `last`. */
type Size = { rows: number; bytes: number; last: number };

/**
 * A family of writes ordered by one number, `at(x)`, between `low` and `high`, whose replay meets
 * Convex's limit on what a transaction writes somewhere between: `bytes` grows the last of
 * seventeen rows, sixteen whole ones of a million characters, past Convex's 16 MiB written; `rows`
 * adds empty rows up to one past Convex's 16,000 documents written, the replay writing a `mints`
 * page beside each 32 of them ({@link inserted}). Where a write's ids fall among the deployment's
 * pages of 32 moves its cost by one page, which `page` covers: the device's ceiling holds within it
 * of where the dry runs found it, whatever counters the next write mints.
 */
const SHAPES: { name: string; low: number; high: number; page: number; at: (x: number) => Size }[] =
  [
    {
      name: "bytes",
      low: 0,
      high: 1_000_000,
      page: 4096,
      at: (last) => ({ rows: 17, bytes: 1_000_000, last }),
    },
    {
      name: "rows",
      low: 1,
      high: LIMITS.documentsWritten + 1,
      page: 2,
      at: (rows) => ({ rows, bytes: 0, last: 0 }),
    },
  ];

type Verdicts = {
  /** The largest write the device's dry runs ran. */
  device: number;
  /** How the deployment settled the write a page under it, and how the device met one over it. */
  under: string;
  over: string;
  /** The largest write the deployment applies, when it refused the device's. */
  deployment?: number;
};

/**
 * The `ceiling` product check: {@link Predicted}, against the private backend
 * `run.ts --race product` deployed the bench's application to, with one device on the addon in
 * this process. For each shape, the device's ceiling is found by dry runs, which throw once their
 * inserts are in and so write nothing: the largest write the device runs. The write a page under
 * it, pushed, must be applied by the deployment (its replay within every limit), and the write a
 * page over it must be refused on the device, typed `limitExceeded`, writing nothing. A deployment
 * that refuses the device's write is red; the check then finds the deployment's own ceiling by
 * pushes, so the report names how far the device's prediction fell short.
 *
 * The `nested` stage holds {@link Undercounted} for `ceilings:saves` over rows a watch holds on
 * the device: the most calls the device runs, whose push the deployment must apply, against the
 * most its replay could, by the room its handler's end left past the load its last call holds
 * back ({@link Guarded}) over what each call cost it, and no more than the fields a push starts a
 * record of ({@link Started}), each call writing one, unless the device's ceiling is the
 * nested calls a push opens ({@link System}), which the deployment's replay holds alike. A dry
 * run the device admits throws, so the deployment decides it as a hosted run
 * (mutations/online.yaml, Deployment): only a refusal is the device's.
 *
 * The `ends` stage holds it for `ceilings:ends`, whose last call is a `rev.create` taking its
 * checkpoint from the join: pushed at the device's ceiling, it must be applied.
 *
 * The `plain` stage runs the same shape as plain Convex (`plain:nests`): its spend and most calls.
 *
 * Each wait it names, one device run, push, watch or deployment call, is bounded by
 * `EMBEDDED_BENCH_GUARD_MS` from when it was named, and a stall names that wait and the device's
 * connection: its sequential pushes run past one such bound live (about 620 s at 200, `plain`
 * alone 413 s, 2026-12-02). It writes `PREFIX.backend.SCALE.ceiling.json` and exits 1 when red.
 */
export class CeilingCheck {
  constructor(private readonly setting: Setting) {}

  /** The `parity` stage alone ({@link Parity}). */
  async parity(): Promise<void> {
    await new Parity(this.setting).run();
  }

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const started = performance.now();
    let stage = "start";
    let pending = "the device's open";
    let since = started;
    let opened = false;
    let guard: ReturnType<typeof setTimeout> | undefined;
    const seconds = (from: number) => Math.round((performance.now() - from) / 1000);
    const verdict = new Verdict(out, scale, "ceiling");
    const failures: string[] = [];
    const untyped: string[] = [];
    const device = new Replica(join(stores, `ceiling-${crypto.randomUUID().slice(0, 8)}.db`), url);
    const connection = (): string =>
      opened ? `${device.fault ?? "no fault"}; ${JSON.stringify(device.state())}` : "not open";
    /**
     * The one wait the check stands at. The guard counts from the last one named, so it fires on a
     * wait that never ended, never on a check whose many sequential pushes each ended in turn.
     */
    const waiting = (wait: string) => {
      pending = wait;
      since = performance.now();
      clearTimeout(guard);
      guard = setTimeout(
        () =>
          verdict.fail(
            `the check stalled past its guard at ${stage}: ${pending}, ${seconds(since)} s into that wait, ${seconds(started)} s into the check; the device: ${connection()}`,
          ),
        guardMs,
      );
    };
    const enter = (next: string) => {
      stage = next;
      console.log(`ceiling: ${next} at ${seconds(started)} s`);
    };
    /** `work`, named the pending wait while it runs. */
    const named = async <T>(wait: string, work: () => Promise<T>): Promise<T> => {
      waiting(wait);
      return await work();
    };
    const idle = (after: string) =>
      named(`${after}: the device's replication online and idle`, () => device.idle());
    waiting(pending);
    await device.open(true);
    opened = true;
    const hosted = new ConvexHttpClient(url);
    const tried = async (size: Size, dry: boolean): Promise<string> => {
      try {
        await named(
          `ceilings:fill of ${size.rows} rows${dry ? ", dry" : ""}: the device's run`,
          () => device.mutation(fill, { run: crypto.randomUUID(), ...size, dry }),
        );
        return "fits";
      } catch (error) {
        const text = String(error);
        if (dry && text.includes("fits")) return "fits";
        return /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
      }
    };
    const pushed = async (size: Size): Promise<string> => {
      const ran = await tried(size, false);
      if (ran !== "fits") return `device: ${ran}`;
      await idle(`ceilings:fill of ${size.rows} rows pushed`);
      const settled = device.settled.findLast((held) => held.function === "ceilings:fill");
      return Settled.outcome(settled);
    };

    const verdicts: Record<string, Verdicts> = {};
    for (const shape of SHAPES) {
      enter(`${shape.name} device`);
      let [low, high] = [shape.low, shape.high];
      if ((await tried(shape.at(low), true)) !== "fits") {
        failures.push(`${shape.name}: the device refused the smallest write`);
        continue;
      }
      if ((await tried(shape.at(high), true)) === "fits") {
        failures.push(`${shape.name}: the device ran the largest write, past every limit`);
        low = high;
      }
      while (high - low > 1) {
        const middle = Math.floor((low + high) / 2);
        const ran = await tried(shape.at(middle), true);
        if (ran === "fits") low = middle;
        else if (ran === "limit") high = middle;
        else {
          failures.push(`${shape.name}: a dry run threw ${ran}`);
          break;
        }
      }
      enter(`${shape.name} push`);
      const under = await pushed(shape.at(low - shape.page));
      const over = await tried(shape.at(low + shape.page), false);
      if (over !== "limit")
        failures.push(`${shape.name}: past the device's ceiling the device answered ${over}`);
      const held: Verdicts = { device: low, under, over };
      verdicts[shape.name] = held;
      if (under === "applied") continue;
      if (under === UNTYPED) {
        untyped.push(`${shape.name}: ${low - shape.page}`);
        continue;
      }
      failures.push(
        `${shape.name}: the device ran ${low - shape.page}, which the deployment ${under}`,
      );
      enter(`${shape.name} deployment`);
      let [fits, past] = [shape.low, low];
      while (past - fits > 1) {
        const middle = Math.floor((fits + past) / 2);
        if ((await pushed(shape.at(middle))) === "applied") fits = middle;
        else past = middle;
      }
      held.deployment = fits;
    }
    enter("nested device");
    const held = `held-${crypto.randomUUID().slice(0, 8)}`;
    for (let from = 0; from < NESTED; from += SEEDED)
      await named(`nests:seed from ${from}: the device's run`, () =>
        device.mutation(seed, { run: held, from, count: SEEDED, body: "a" }),
      );
    for (let from = 0; from < NESTED; from += SEEDED)
      await named(`ceilings:own from ${from}: the device's run`, () =>
        device.mutation(own, { run: held, from, count: SEEDED }),
      );
    let unown = () => {};
    waiting(`ceilings:owners: the device's watch answering ${NESTED} parents`);
    await new Promise<void>((resolve) => {
      unown = device.watch(owners, { run: held }, (rows) => {
        if (Array.isArray(rows) && rows.length === NESTED) resolve();
      });
    });
    let unwatch = () => {};
    waiting(`nests:list: the device's watch answering ${NESTED} rows`);
    await new Promise<void>((resolve) => {
      unwatch = device.watch(list, { run: held }, (rows) => {
        if (Array.isArray(rows) && rows.length === NESTED) resolve();
      });
    });
    await idle("the run's rows seeded");
    const ran = async (calls: number): Promise<string> => {
      console.log(`ceiling: nested dry ${calls} at ${seconds(started)} s`);
      try {
        await named(`ceilings:saves of ${calls} calls, dry: the device's run`, () =>
          device.mutation(saves, { run: held, calls, checkpoints: true, dry: true }),
        );
        return "fits";
      } catch (error) {
        const text = String(error);
        const [, read] = /fits (\d+) /.exec(text) ?? [];
        if (read !== undefined) return Number(read) === calls ? "fits" : `read ${read}`;
        console.log(`ceiling: nested refused ${calls}: ${text.slice(0, 400)}`);
        if (text.includes(Limit.contexts())) return "contexts";
        return /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
      }
    };
    const saved = async (calls: number, checkpoints = true) => {
      let predicted: unknown;
      try {
        predicted = await named(`ceilings:saves of ${calls} calls: the device's run`, () =>
          device.mutation(saves, { run: held, calls, checkpoints, dry: false }),
        );
      } catch (error) {
        const text = String(error);
        const outcome = /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
        return { calls, checkpoints, outcome, predicted: undefined, replay: undefined };
      }
      await idle(`ceilings:saves of ${calls} calls pushed`);
      const settled = device.settled.findLast((write) => write.function === "ceilings:saves");
      const first: { spent?: Spent } | null = await named(
        `ceilings:saves of ${calls} calls: the deployment's nests:get`,
        () => hosted.query(got, { run: held, n: 0 }),
      );
      const outcome = Settled.outcome(settled);
      return { calls, checkpoints, outcome, predicted, replay: first?.spent };
    };
    let [admitted, refused, bound] = [0, NESTED, "limit"];
    if ((await ran(NESTED)) === "fits") {
      failures.push(`nested: the device ran ${NESTED} calls, past every limit`);
      admitted = NESTED;
    }
    while (refused - admitted > 1) {
      const middle = Math.floor((admitted + refused) / 2);
      const outcome = await ran(middle);
      if (outcome === "fits") admitted = middle;
      else if (outcome === "limit" || outcome === "contexts") [refused, bound] = [middle, outcome];
      else {
        failures.push(`nested: a dry run of ${middle} calls threw ${outcome}`);
        break;
      }
    }
    const over = await ran(admitted + PAGE);
    enter("nested replay");
    const below = await saved(admitted - 1);
    const at = await saved(admitted);
    const nested: Verdicts = { device: admitted, under: at.outcome, over };
    verdicts.nested = nested;
    if (at.outcome === UNTYPED) untyped.push(`nested: ${admitted} calls`);
    else if (at.outcome !== "applied")
      failures.push(`nested: the device ran ${admitted} calls, which the deployment ${at.outcome}`);
    if (over !== bound)
      failures.push(`nested: past the device's ceiling the device answered ${over}`);
    if (at.outcome === UNTYPED || below.outcome === UNTYPED) {
      if (below.outcome === UNTYPED) untyped.push(`nested: ${admitted - 1} calls`);
    } else if (below.replay === undefined || at.replay === undefined)
      failures.push(
        `nested: the replay's spend at ${admitted - 1} and ${admitted} calls is unread`,
      );
    else {
      const spent = (replay: Spent) => replay.queries + replay.predicted;
      const call = spent(at.replay) - spent(below.replay);
      const room = LIMITS.indexRanges - LIMITS.callIndexRanges - spent(at.replay);
      let started = admitted;
      while (Start.of(started + 1)) started++;
      nested.deployment = Math.min(admitted + Math.floor(room / call), started);
      if (bound === "contexts") nested.deployment = Math.min(nested.deployment, admitted);
      else if (nested.deployment >= admitted + PAGE)
        failures.push(
          `nested: the replay of ${admitted} calls left ${room} index ranges at ${call} a call and a push starts a record of ${started} fields, so it applies ${nested.deployment}, which the device refused`,
        );
    }
    enter("nested spend");
    const spends: Record<string, unknown>[] = [below, at];
    for (const checkpoints of [false, true])
      for (const calls of [1, 2, 4, admitted]) spends.push(await saved(calls, checkpoints));

    enter("plain");
    const plain =
      this.setting.plain === undefined ? hosted : new ConvexHttpClient(this.setting.plain);
    const control = `plain-${crypto.randomUUID().slice(0, 8)}`;
    for (let from = 0; from < PLAIN; from += PLAIN_SEEDED)
      await named(`controls:seed from ${from}: the plain deployment's run`, () =>
        plain.mutation(plainSeed, { run: control, from, count: PLAIN_SEEDED }),
      );
    const controlled = async (
      calls: number,
      checkpoints: boolean,
      dry: boolean,
      callee: "plain" | "controls" | "reused" | "heavy" = "plain",
    ) => {
      try {
        const replay: Spent = await named(
          `plain:nests of ${calls} calls${dry ? ", dry" : ""}: the plain deployment's run`,
          () => plain.mutation(plainNests, { run: control, calls, checkpoints, callee, dry }),
        );
        return { plain: true, calls, checkpoints, callee, outcome: "applied", replay };
      } catch (error) {
        const text = String(error);
        const [, read, json] = /fits (\d+) (\{[^}]*\})/.exec(text) ?? [];
        if (read !== undefined && json !== undefined) {
          const replay: Spent = JSON.parse(json);
          const outcome = Number(read) === calls ? "fits" : `read ${read}`;
          return { plain: true, calls, checkpoints, callee, outcome, replay };
        }
        const outcome = /Too many/.test(text) ? "limit" : text.slice(0, 300);
        return { plain: true, calls, checkpoints, callee, outcome, replay: undefined };
      }
    };
    for (const checkpoints of [false, true])
      for (const calls of [4, admitted]) spends.push(await controlled(calls, checkpoints, false));
    for (const callee of ["controls", "reused", "heavy"] as const)
      for (const calls of [4, admitted]) spends.push(await controlled(calls, false, false, callee));
    const ceilings: Record<string, unknown> = {};
    for (const checkpoints of [false, true]) {
      let [fits, past] = [0, PLAIN];
      const top = await controlled(PLAIN, checkpoints, true);
      if (top.outcome === "fits") fits = past;
      while (past - fits > 1) {
        const middle = Math.floor((fits + past) / 2);
        const tried = await controlled(middle, checkpoints, true);
        if (tried.outcome === "fits") fits = middle;
        else past = middle;
        if (tried.outcome !== "fits" && tried.outcome !== "limit")
          ceilings[`${checkpoints ? "saves" : "fan"} ${middle}`] = tried.outcome;
      }
      ceilings[checkpoints ? "saves" : "fan"] = fits;
      spends.push(await controlled(fits, checkpoints, true));
    }

    enter("ends device");
    const sent = async (reference: typeof ends, args: Record<string, unknown>) => {
      const revIds = Array.isArray(args.revIds) ? args.revIds.length : undefined;
      const name = `${getFunctionName(reference)} ${JSON.stringify({ ...args, revIds })}`;
      let predicted: unknown;
      try {
        predicted = await named(`${name}: the device's run`, () =>
          device.mutation(reference, { run: held, ...args }),
        );
      } catch (error) {
        const text = String(error);
        const outcome = /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
        return { ...args, outcome, predicted: undefined, replay: undefined };
      }
      await idle(`${name} pushed`);
      const settled = device.settled.findLast(
        (write) => write.function === getFunctionName(reference),
      );
      const first: { spent?: Spent } | null = await named(
        `${name}: the deployment's nests:get`,
        () => hosted.query(got, { run: held, n: 0 }),
      );
      return {
        ...args,
        outcome: Settled.outcome(settled),
        predicted,
        replay: first?.spent,
      };
    };
    const reached = async (reads: number): Promise<string> => {
      try {
        await named(`ceilings:ends of ${reads} reads, dry: the device's run`, () =>
          device.mutation(ends, { run: held, reads, dry: true }),
        );
        return "fits";
      } catch (error) {
        const text = String(error);
        if (text.includes(`fits ${reads} `)) return "fits";
        return /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
      }
    };
    let [fewest, most]: [number, number] = [0, LIMITS.indexRanges];
    if ((await reached(fewest)) !== "fits") failures.push("ends: the device refused no reads");
    while (most - fewest > 1) {
      const middle = Math.floor((fewest + most) / 2);
      const outcome = await reached(middle);
      if (outcome === "fits") fewest = middle;
      else if (outcome === "limit") most = middle;
      else {
        failures.push(`ends: a dry run of ${middle} reads threw ${outcome}`);
        break;
      }
    }
    enter("ends replay");
    const beyond = await reached(fewest + 1);
    const ending = await sent(ends, { reads: fewest, dry: false });
    const closing: Verdicts = { device: fewest, under: ending.outcome, over: beyond };
    verdicts.ends = closing;
    spends.push(ending);
    if (beyond !== "limit")
      failures.push(`ends: past the device's ceiling the device answered ${beyond}`);
    if (ending.outcome !== "applied")
      failures.push(
        `ends: run at its dry runs' ceiling of ${fewest} reads, the record came to ${ending.outcome} (the device's own refusal unless it was pushed)`,
      );
    enter("ends deployment");
    let [fits, past]: [number, number] =
      ending.outcome === "applied" ? [fewest, LIMITS.indexRanges] : [0, fewest];
    while (past - fits > 1) {
      const middle = Math.floor((fits + past) / 2);
      if ((await sent(ends, { reads: middle, dry: false })).outcome === "applied") fits = middle;
      else past = middle;
    }
    closing.deployment = fits;

    enter("texts");
    await sent(trio, { calls: 4, fields: 3 });
    for (const fields of [1, 3]) spends.push(await sent(trio, { calls: 4, fields }));

    enter("kinds");
    const sorted = `kinds-${crypto.randomUUID().slice(0, 8)}`;
    await sent(sorts, { run: sorted, rows: MIXED });
    let unlist = () => {};
    waiting(`kinds:listed: the device's watch answering ${MIXED} rows`);
    await new Promise<void>((resolve) => {
      unlist = device.watch(listed, { run: sorted }, (rows) => {
        if (Array.isArray(rows) && rows.length === MIXED) resolve();
      });
    });
    await idle("the kinds rows sorted");
    for (const fields of [["text"], ...KINDS.map((kind) => [kind]), ["text", ...KINDS]])
      spends.push(await sent(mixes, { kinds: sorted, calls: MIXED, fields }));
    unlist();

    enter("deep");
    for (const [field, width] of DEEP) {
      const deep = `deep-${crypto.randomUUID().slice(0, 8)}`;
      await sent(sorts, { run: deep, rows: MIXED });
      let undeep = () => {};
      waiting(`kinds:listed of ${deep}: the device's watch answering ${MIXED} rows`);
      await new Promise<void>((resolve) => {
        undeep = device.watch(listed, { run: deep }, (rows) => {
          if (Array.isArray(rows) && rows.length === MIXED) resolve();
        });
      });
      await idle(`the ${field} rows sorted`);
      spends.push(await sent(mixes, { kinds: deep, calls: MIXED, fields: [field], width }));
      undeep();
    }

    enter("keeps");
    const kept = async (mode: "create" | "restore" | "retain" | "owned", calls: number) => {
      if (mode !== "restore") return await sent(keeps, { calls, mode, revIds: [] });
      const created = await sent(keeps, { calls, mode: "create", revIds: [] });
      spends.push(created);
      const revIds = Revised.decode(created.predicted) ?? [];
      let unheld = () => {};
      waiting(`ceilings:kept of ${revIds.length} revisions: the device's watch holding each whole`);
      await new Promise<void>((resolve) => {
        unheld = device.watch(holds, { run: held, revIds }, (revisions) => {
          if (
            Array.isArray(revisions) &&
            revisions.length === revIds.length &&
            revisions.every((revision) => typeof revision === "object" && revision !== null)
          )
            resolve();
        });
      });
      const restored = await sent(keeps, { calls, mode, revIds });
      unheld();
      return restored;
    };
    for (const calls of [1, MIXED]) {
      for (const mode of ["restore", "retain"] as const) spends.push(await kept(mode, calls));
      spends.push(await sent(keeps, { calls, mode: "inserted", revIds: [] }));
    }
    const settled = (what: string, calls: number, outcome: unknown): void => {
      if (outcome === "applied" || Settled.rejected(outcome)) return;
      if (outcome === UNTYPED) untyped.push(`${what}: ${calls} calls`);
      else if (outcome === "limit")
        failures.push(`${what}: the device refused ${calls} calls past a limit`);
      else
        failures.push(
          `${what}: the device ran ${calls} calls, which the deployment ${String(outcome)}`,
        );
    };
    for (const [mode, shape] of Object.entries(SHAPED)) {
      const one = await sent(keeps, { calls: 1, mode, revIds: [] });
      const many = await sent(keeps, { calls: SHAPED_CALLS, mode, revIds: [] });
      spends.push(one, many);
      settled(`keeps ${mode}`, 1, one.outcome);
      settled(`keeps ${mode}`, SHAPED_CALLS, many.outcome);
      const short = Undercount.step(one, many, shape);
      if (short !== undefined) failures.push(short);
    }
    let created = 2 * admitted;
    for (const mode of ["create", "restore", "retain", "owned"] as const) {
      enter(`keeps ${mode} ceiling`);
      let [fits, past] = [MIXED, mode === "restore" ? created : 2 * admitted];
      let spend: Record<string, unknown> | undefined;
      let over = "untried";
      while (past - fits > 1) {
        const middle = Math.floor((fits + past) / 2);
        const tried = await kept(mode, middle);
        if (tried.outcome === UNTYPED) untyped.push(`keeps ${mode}: ${middle} calls`);
        if (tried.outcome === "limit" || tried.outcome === UNTYPED) {
          past = middle;
          over = String(tried.outcome);
        } else {
          fits = middle;
          if (Settled.rejected(tried.outcome)) spends.push(tried);
          else spend = tried;
          settled(`keeps ${mode}`, middle, tried.outcome);
        }
      }
      if (spend !== undefined) spends.push(spend);
      verdicts[`keeps ${mode}`] = { device: fits, under: String(spend?.outcome), over };
      if (mode === "create") created = fits + 1;
    }
    for (const spend of spends) {
      if (Settled.rejected(spend.outcome)) failures.push(`rejected: ${JSON.stringify(spend)}`);
      const short = Undercount.of(spend);
      if (short !== undefined) failures.push(short);
    }
    unwatch();
    unown();
    waiting("the device's destroy");
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      workload: "ceiling",
      ops: SHAPES.length,
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
      stats: { verdicts, spends, plain: ceilings, untyped },
    };
    for (const [name, held] of Object.entries(verdicts))
      console.log(`ceiling: ${name} ${JSON.stringify(held)}`);
    for (const spend of spends) console.log(`ceiling: nested spend ${JSON.stringify(spend)}`);
    console.log(`ceiling: plain ceilings ${JSON.stringify(ceilings)}`);
    for (const held of untyped) console.log(`ceiling: ${UNTYPED} ${held}`);
    for (const failure of failures) console.error(`ceiling: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.ceiling.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

/**
 * The `parity` stage ({@link Predicted} against plain Convex): each op of {@link PARITY} as plain
 * Convex runs it (`controls:*`) and as a replicated function a device runs (`ceilings:*`), at `n`
 * and `m`, the replicated one at `m` less {@link PARITY_EPSILON}, inserts at {@link inserted}. A
 * write the device commits must be applied; a query must answer whole online, from the
 * deployment's page, and offline while the watch showing it is held. Red where plain Convex
 * completes and the replicated op does not.
 */
class Parity {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "parity");
    let stage = "start";
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const started = performance.now();
    const device = new Replica(join(stores, `parity-${crypto.randomUUID().slice(0, 8)}.db`), url);
    await device.open(true);
    const plain =
      this.setting.plain === undefined
        ? new ConvexHttpClient(url)
        : new ConvexHttpClient(this.setting.plain);
    const caught = async (work: () => Promise<unknown>): Promise<string> => {
      try {
        const answer = await work();
        return typeof answer === "number" ? String(answer) : "applied";
      } catch (error) {
        const text = String(error);
        return /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
      }
    };
    const written = async (
      reference: FunctionReference<"mutation">,
      args: Record<string, Value>,
    ): Promise<string> => {
      const ran = await caught(async () => await device.mutation(reference, args));
      if (ran === "limit" || !/^(applied|\d+)$/.test(ran)) return `device: ${ran}`;
      await device.idle();
      const name = getFunctionName(reference);
      return Settled.outcome(device.settled.findLast((held) => held.function === name));
    };
    /**
     * The watch's first answer, and its stop: an app showing the answer holds it, so its offline
     * read answers the held result ({@link Unreturned}); dropped first, its rows are gone
     * ({@link Shown}).
     */
    const answered = (reference: FunctionReference<"query">, args: Record<string, Value>) =>
      new Promise<{ answer: string; stop: () => void }>((resolve) => {
        let stop = () => {};
        let first = true;
        const settle = (answer: string) => {
          if (!first) return;
          first = false;
          resolve({ answer, stop: () => stop() });
        };
        stop = device.watch(
          reference,
          args,
          (answer: unknown) => settle(String(answer)),
          (error: unknown) => {
            const text = String(error);
            settle(/Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300));
          },
        );
      });
    const seeded = async (run: string, rows: number): Promise<void> => {
      for (let from = 0; from < rows; from += SEEDED_ROWS) {
        const count = Math.min(SEEDED_ROWS, rows - from);
        const outcome = await written(fill, { run, rows: count, bytes: 0, last: 0, dry: false });
        if (outcome !== "applied") throw new Error(`parity: seeding ${run} ${outcome}`);
        await plain.mutation(plainSeed, { run, count, from });
      }
    };
    const rows: Record<string, unknown>[] = [];
    const failures: string[] = [];
    for (const { op, n, m } of PARITY) {
      const run = `parity-${op}-${crypto.randomUUID().slice(0, 8)}`;
      stage = `${op} seed`;
      if (op !== "inserts" && op !== "collect") await seeded(run, m);
      for (const [size, at] of [
        ["n", n],
        ["m", m],
      ] as const) {
        stage = `${op} ${size}`;
        if (op === "collect") await seeded(`${run}-${size}`, at);
        const ours = op === "inserts" ? inserted(at) : size === "n" ? at : at - PARITY_EPSILON[op];
        const row: Record<string, unknown> = { op, size, plainAt: at, oursAt: ours };
        if (op === "inserts") {
          row.plain = await caught(
            async () => await plain.mutation(plainFill, { run: `${run}-${size}`, count: at }),
          );
          row.online = await written(fill, {
            run: `${run}-${size}`,
            rows: ours,
            bytes: 0,
            last: 0,
            dry: false,
          });
        } else if (op === "patches") {
          row.plain = await caught(
            async () => await plain.mutation(plainPatch, { run, count: at }),
          );
          row.online = await written(patched, { run, count: ours });
        } else {
          const [reference, control] = op === "collect" ? [all, plainAll] : [joined, plainJoined];
          const args: Record<string, Value> =
            op === "collect" ? { run: `${run}-${size}` } : { run, count: ours };
          row.plain = await caught(
            async () => await plain.query(control, op === "collect" ? args : { run, count: at }),
          );
          const watched = await answered(reference, args);
          row.online = watched.answer;
          await device.online(false);
          row.offline = await caught(async () => await device.query(reference, args));
          watched.stop();
          await device.online(true);
        }
        const fits = (outcome: unknown, want: number) =>
          outcome === "applied" || outcome === String(want);
        const complete =
          fits(row.online, ours) && (row.offline === undefined || fits(row.offline, ours));
        row.pass = !fits(row.plain, at) || complete;
        rows.push(row);
        console.log(`parity: ${JSON.stringify(row)}`);
        if (row.pass !== true)
          failures.push(
            `${op} at ${String(ours)}: plain ${String(row.plain)} at ${String(at)}, online ${String(row.online)}${row.offline === undefined ? "" : `, offline ${JSON.stringify(row.offline)}`}`,
          );
      }
    }
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      workload: "parity",
      ops: rows.length,
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
      stats: { parity: rows },
    };
    for (const failure of failures) console.error(`parity: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.parity.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

/** {@link Undercounted}: what one view whose `B` log runs past its base adds, counted once on a cloud deployment (2026-11-10). */
const VIEW_PAST_BOUND = 1;

/** A record {@link System} refuses past Convex's system timeout, which no other refusal is. */
const UNTYPED = "untyped";
const REJECTED = "rejected";

/** convex-backend `isolate/src/termination.rs`, `SystemTimeoutError`, as a preview words it. */
const SYSTEM_TIMEOUT = /timed out performing too many system operations/;

class Settled {
  static outcome(this: void, settled: Record<string, unknown> | undefined): string {
    const held = settled?.outcome;
    const outcome = typeof held === "string" ? held : "unsettled";
    if (outcome !== "rejected") return outcome;
    const cause = typeof settled?.cause === "string" ? settled.cause : "";
    if (settled?.code === "EMBEDDED_REJECTED" && SYSTEM_TIMEOUT.test(cause)) return UNTYPED;
    return `${REJECTED} ${String(settled?.code)}: ${cause.slice(0, 200)}`;
  }

  /** Whether `outcome` is a refusal the deployment settled, other than {@link System}'s. */
  static rejected(this: void, outcome: unknown): boolean {
    return typeof outcome === "string" && outcome.startsWith(REJECTED);
  }
}

/** {@link Started}: whether a push starts a record naming `fields` text fields of hosted rows, as its first. */
class Start {
  static of(this: void, fields: number): boolean {
    const need = [
      { databaseQueries: LIMITS.startIndexRanges + LIMITS.stampIndexRanges },
      Meter.SETTLE,
      Meter.born(fields, 0, 0),
      Meter.record([]),
    ].reduce((sum, usage) => sum + (usage.databaseQueries ?? 0), 0);
    return need <= LIMITS.indexRanges;
  }
}

/** The revision ids a `keeps` run answered, read from what the device returned. */
class Revised {
  static decode(this: void, answered: unknown): string[] | undefined {
    if (typeof answered !== "object" || answered === null) return undefined;
    const ids: unknown = Reflect.get(answered, "revIds");
    if (!Array.isArray(ids)) return undefined;
    return ids.filter((id): id is string => typeof id === "string");
  }
}

/**
 * {@link Undercounted} for one push: the device's run, its handler's spend and what it held past
 * it, at least the replay's at the same line and the load its next call holds back
 * ({@link Guarded}), else the shortfall it names.
 */
class Undercount {
  static #spent(this: void, held: unknown): number | undefined {
    if (typeof held !== "object" || held === null) return undefined;
    const queries: unknown = Reflect.get(held, "queries");
    const predicted: unknown = Reflect.get(held, "predicted");
    return typeof queries === "number" && typeof predicted === "number"
      ? queries + predicted
      : undefined;
  }

  static step(
    this: void,
    one: Record<string, unknown>,
    many: Record<string, unknown>,
    shape: { views: boolean; excess?: { at: number; within: number } },
  ): string | undefined {
    if (one.outcome !== "applied" || many.outcome !== "applied") return undefined;
    const spent = [one.predicted, one.replay, many.predicted, many.replay].map(Undercount.#spent);
    const [device, replay, devices, replays] = spent;
    if (
      device === undefined ||
      replay === undefined ||
      devices === undefined ||
      replays === undefined
    )
      return undefined;
    const [added, replayed] = [devices - device, replays - replay];
    const { excess } = shape;
    const past = added - replayed - (excess?.at ?? 0);
    if (
      excess === undefined
        ? -past <= (shape.views ? VIEW_PAST_BOUND : 0)
        : Math.abs(past) <= excess.within
    )
      return undefined;
    const short =
      past > 0 ? "overcount" : added < replayed ? "undercount" : "under its measured excess";
    return `${short}: ${String(many.mode)} the device added ${added} over ${String(many.calls)} calls, the replay ${replayed}${excess === undefined ? "" : ` and ${excess.at} past it`}`;
  }

  static of(this: void, spend: Record<string, unknown>): string | undefined {
    if (spend.outcome !== "applied") return undefined;
    const device = Undercount.#spent(spend.predicted);
    const replay = Undercount.#spent(spend.replay);
    if (device === undefined || replay === undefined) return undefined;
    const need = replay + LIMITS.callIndexRanges;
    if (device >= need) return undefined;
    const named = Object.fromEntries(
      Object.entries(spend).filter(([key]) => key !== "predicted" && key !== "replay"),
    );
    return `undercount: ${JSON.stringify(named)} the device held ${device}, the replay ${replay} and a call's ${LIMITS.callIndexRanges}`;
  }
}
