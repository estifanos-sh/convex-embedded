import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { Limit } from "../src/lib/limit";
import { LIMITS } from "../src/lib/limits";
import { record } from "../src/lib/record";
import { Calls } from "./linear/convex/calls";
import { Footprint } from "./linear/footprint";
import { Marks } from "./marks";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ShownStage } from "./shown";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Load, Nested } from "../../../docs/spec/runtime/meta.yaml";
import type { Seated, Serial, Staged } from "../../../docs/spec/mutations/nested.yaml";
import type { Barrier } from "../../../docs/spec/mutations/online.yaml";
import type { Made } from "../../../docs/spec/mutations/revisions.yaml";
import type { Held } from "../../../docs/spec/sync/pages.yaml";
import type {
  Convex,
  Predicted,
  Replay,
  Room,
  System,
} from "../../../docs/spec/runtime/limits/transactions.yaml";

const seed = makeFunctionReference<"mutation">("nests:seed");
const fan = makeFunctionReference<"mutation">("nests:fan");
const large = makeFunctionReference<"mutation">("nests:large");
const spread = makeFunctionReference<"mutation">("nests:spread");
const saves = makeFunctionReference<"mutation">("nests:saves");
const chained = makeFunctionReference<"mutation">("nests:chained");
const floating = makeFunctionReference<"mutation">("nests:floating");
const echo = makeFunctionReference<"mutation">("nests:echo");
const touch = makeFunctionReference<"mutation">("nests:touch");
const fifo = makeFunctionReference<"mutation">("nests:fifo");
const siblings = makeFunctionReference<"mutation">("nests:siblings");
const keeps = makeFunctionReference<"mutation">("nests:keeps");
const list = makeFunctionReference<"query">("nests:list");
const retext = makeFunctionReference<"mutation">("nests:retext");
const peek = makeFunctionReference<"mutation">("nests:peek");
const get = makeFunctionReference<"query">("nests:get");
const stored = makeFunctionReference<"query">("local/nests:held");

type Nest = { _id: string; n: number; body: string; spent?: Record<string, number> };
type Echoed = { spent?: { read?: string | null } };

/** The nested calls of the smaller scale; the larger makes ten times as many. */
const CALLS = Number(process.env.EMBEDDED_NESTED_CALLS ?? 4);
/** `saves`' smaller scale. */
const SAVES = Number(process.env.EMBEDDED_NESTED_SAVES ?? 3);
/**
 * The device's ceiling of `saves` rows: each row opens two nested calls, its write and its
 * revision's `rev.create`, of the handlers' share of a push's nested calls ({@link System}), so
 * `EDGE` rows open every call that share holds, and land, and `REFUSED` one row more.
 */
const EDGE = Math.floor((LIMITS.pushContexts - LIMITS.replayContexts - LIMITS.settleContexts) / 2);
const REFUSED = EDGE + 1;
/** `wide`'s rows, each of whose collaborative text one record writes ({@link Room}). */
const WIDE = Number(process.env.EMBEDDED_NESTED_WIDE ?? 40);
/** Convex keeps a function execution's first 256 log lines. */
const LINES = 256;
/** What the deployment's run spends, counted as Convex counts it, at each scale. */
const METRICS = [
  "databaseQueries",
  "documentsRead",
  "documentsWritten",
  "bytesRead",
  "bytesWritten",
];
/** A linear cost grows 10x from one scale to the next and a quadratic 100x; past this is red. */
const LINEAR = 20;
/** The large probe's rows: each a text of `TEXT` characters, the first `WRITTEN` written. */
const ROWS = Number(process.env.EMBEDDED_NESTED_ROWS ?? 10);
const WRITTEN = Number(process.env.EMBEDDED_NESTED_WRITTEN ?? 6);
const TEXT = Number(process.env.EMBEDDED_NESTED_TEXT ?? 1_000_000);
/** The landing probe's texts, whose reads plain Convex holds under its 16 MiB. */
const LANDING = Number(process.env.EMBEDDED_NESTED_LANDING ?? 500_000);
/** How a push names a record it refused past Convex's bytes read ({@link Convex}). */
const LIMITED =
  "EMBEDDED_INADMISSIBLE: Too many bytes read in a single function execution (limit: 16777216 bytes)";
/** The functions that take savepoints, whose settlements name revisions that are neither Heads nor rejections. */
const SAVING = new Set(["nests:saves", "nests:keeps"]);
/** The function whose run the deployment's writer turns aside, whose Heads are intended. */
const TURNED = "nests:peek";
/** Which of two sibling nested calls write: both, only the first, only the second. */
const SIBLINGS = [
  [true, true],
  [true, false],
  [false, true],
];
/** A nested or component call of the deployment's run as its `Calls` line counts it. */
type Called = { target: string; args: number; result: number; bytes: number; viewed: number };

/**
 * The `nested` product check: {@link Seated}, {@link Nested} and {@link Load}, against the private backend `run.ts --venue backend` deployed the
 * bench's application to, with one device on the addon in this process.
 *
 * First `shown` (`bench/shown.ts`): the rows a held watch shows are the store's when it shows them,
 * and a dropped watch's leave, a run refusing their absence decided by the deployment.
 * 1. `siblings`: a device runs `nests:siblings`, whose two nested calls start together, each
 *    inserting a row and writing a seeded row's text, or one of them writing nothing; every row
 *    and text reaches the deployment and a second device ({@link Serial}).
 * 2. `scale`: an idle device holding a watch of the run's rows runs `nests:fan` (a row per nested
 *    call), `nests:spread` (its run views every row's field, then a nested call per row) at
 *    `CALLS` and ten times as many, and `nests:saves` (a checkpoint of every row after its calls)
 *    at `SAVES` and `EDGE` rows, the device's ceiling: every nested call's write lands, counted on the rows, `fan`'s
 *    spend grows at most `LINEAR` times and a nested call's argument and answer bytes, over the
 *    calls the capped log holds, a tenth of it, taken at the same call index at both scales and along the larger run. `nests:saves` at `REFUSED` rows crosses the device's
 *    ceiling of nested calls and is refused `limitExceeded`, typed, writing nothing ({@link Predicted}, {@link System}).
 * 3. `chained`: a nested call chained off an un-awaited one lands, or the record is refused
 *    `EMBEDDED_UNSUPPORTED` writing neither. `floating`: a nested call that throws, which the
 *    handler never awaits, fails the run as Convex fails it on the unhandled rejection: the record
 *    is refused and its caller's write never lands. `fifo`: a deployment's run of a nested query made
 *    before its caller's insert runs it first, in Convex's syscall order, seeing none of the rows.
 *    `barrier`: a device drops the page holding a row once its write's push is answered, then runs
 *    `nests:echo`, which goes to the deployment: the call reads the written body, and the check
 *    reports whether the device watched what the deployment owes it of that row first ({@link Barrier}).
 * 4. `large`: `ROWS` texts of `TEXT` characters each, which a device holds and whose run reads
 *    them all, writes `WRITTEN` of them and then calls a nested mutation: the record is refused
 *    `limitExceeded`, typed, writing nothing, where Convex's own reads cross its 16 MiB, never
 *    for the replay's ({@link Convex}, {@link Replay}); over texts of `LANDING` characters it lands.
 * 5. `saves`: `nests:saves` (a nested call per row, then a revision of each) over rows the
 *    device holds and over rows it never read, and `nests:keeps` (`CALLS` nested calls each
 *    inserting a row and taking its revision between the caller's) land on the deployment
 *    ({@link Staged}, {@link Made}).
 * 6. `backed`: `nests:peek` from an offline device writes the first row's text, then the last
 *    row's plain column by a nested call; the deployment's writer turns the first row aside, so its
 *    run writes no text there, once leaving the text as the device read it and once moving it:
 *    the moved text, seated at the call and never written, is stored back, so that push writes
 *    more documents than the other ({@link Seated}).
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.nested.json` and exits 1 when red.
 */
export class NestedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "nested");
    const guard = setTimeout(
      () =>
        void device.stall().then(
          (said) => verdict.fail(`the check stalled past its guard at ${stage}: ${said}`),
          (error: unknown) =>
            verdict.fail(`the check stalled past its guard at ${stage}: ${String(error)}`),
        ),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const wire = { sent: 0, owed: 0, echo: 0, named: "" };
    const device = new Replica(join(stores, `nested-${crypto.randomUUID().slice(0, 8)}.db`), url, {
      taps: {
        sent: (text) => {
          wire.sent += 1;
          if (wire.named !== "" && text.includes('"kind":"owed"') && text.includes(wire.named))
            wire.owed ||= wire.sent;
          if (text.includes('"type":"Mutation"') && /nests[^"]*:echo"/.test(text))
            wire.echo ||= wire.sent;
        },
      },
    });
    await device.open(true);
    const settled = async <T>(
      run: string,
      query: FunctionReference<"query">,
      args: Record<string, Value>,
      done: (answer: T) => boolean,
    ): Promise<T | undefined> => {
      let last: T | undefined;
      let stop = () => {};
      const ok = await Promise.race([
        new Promise<true>((resolve) => {
          stop = watcher.onUpdate(query, args, (answer: T) => {
            last = answer;
            if (done(answer)) resolve(true);
          });
        }),
        new Promise<false>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
      stop();
      if (!ok) failures.push(`${run}: the deployment's rows did not settle within ${settleMs} ms`);
      return last;
    };
    /** The run's rows watched until `calls` show, kept until the stop it answers ({@link Held}). */
    const watched = async (run: string, calls: number): Promise<() => void> => {
      let stop = () => {};
      await Promise.race([
        new Promise<void>((resolve) => {
          stop = device.watch<Nest[]>(list, { run }, (rows) => {
            if (rows.length === calls) resolve();
          });
        }),
        new Promise((resolve) => setTimeout(resolve, settleMs)),
      ]);
      return stop;
    };
    const held = async (
      query: FunctionReference<"query">,
      args: Record<string, Value>,
    ): Promise<() => void> => {
      let stop = () => {};
      await Promise.race([
        new Promise<void>((resolve) => {
          stop = device.watch(query, args, (answer) => {
            if (answer !== null && answer !== undefined) resolve();
          });
        }),
        new Promise((resolve) => setTimeout(resolve, settleMs)),
      ]);
      return stop;
    };

    const holds: Record<string, number> = {};
    const counted = async (site: string, run: string) => {
      holds[site] = Number(await device.query(stored, { run }));
      console.log(`nested: ${site} starts with ${holds[site]} rows held`);
    };

    const watcher = new ConvexClient(url);
    stage = "shown";
    const shown = await new ShownStage(device, watcher, settleMs).run(CALLS);
    failures.push(...shown.failures);

    const second = new Replica(join(stores, `nested-${crypto.randomUUID().slice(0, 8)}.db`), url);
    await second.open(true);
    const reached: Record<string, unknown>[] = [];
    for (const writes of SIBLINGS) {
      const run = `siblings-${writes.map(Number).join("")}-${crypto.randomUUID().slice(0, 8)}`;
      stage = `siblings ${run}`;
      await hosted.mutation(seed, { run, from: 0, count: writes.length, body: "a" });
      const stopped = await held(list, { run });
      await counted(`siblings ${writes.map(Number).join("")}`, run);
      try {
        await device.mutation(siblings, { run, writes });
      } catch (error) {
        failures.push(`siblings ${run}: the device's run threw ${String(error).slice(0, 400)}`);
      } finally {
        stopped();
      }
      const wanted = writes.filter(Boolean).length;
      const count = (rows: readonly Nest[] | undefined) => ({
        rows: rows?.filter(({ body }) => body === "born").length ?? 0,
        values: rows?.filter(({ body }) => body === "a!").length ?? 0,
      });
      const whole = (rows: Nest[]) =>
        count(rows).rows === wanted &&
        writes.every((write, at) => rows[at]?.body === (write ? "a!" : "a"));
      const deployment = count(await settled<Nest[]>(run, list, { run }, whole));
      const elsewhere = count(
        await Promise.race([
          second.until<Nest[]>(list, { run }, whole),
          new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
        ]),
      );
      reached.push({ writes, wanted, deployment, elsewhere, fault: device.fault });
      console.log(
        `nested: siblings ${writes.join(",")}: ${wanted} rows and values written; the deployment has ${deployment.rows} rows, ${deployment.values} values; a second device ${elsewhere.rows}, ${elsewhere.values}`,
      );
      if (deployment.rows !== wanted || deployment.values !== wanted)
        failures.push(
          `siblings ${run}: the deployment has ${deployment.rows} rows and ${deployment.values} values of ${wanted}; the device's fault ${device.fault}`,
        );
      if (elsewhere.rows !== wanted || elsewhere.values !== wanted)
        failures.push(
          `siblings ${run}: a second device has ${elsewhere.rows} rows and ${elsewhere.values} values of ${wanted}`,
        );
    }
    await second.destroy();

    if (out === undefined) verdict.fail("the check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    /** The calls of the last push from `since` that made a nested call: Convex logs each attempt. */
    const logged = async (since: number) => {
      await marks.fence(hosted);
      let last = { nested: [] as Called[], components: [] as Called[], lines: 0 };
      for (const event of marks.lines(since)) {
        if (event.identifier !== "embedded:push") continue;
        const nested: Called[] = [];
        const components: Called[] = [];
        for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
          const messages = record(line)?.messages;
          if (!Array.isArray(messages)) continue;
          const parts = messages.map((part) => String(part).replace(/^'|'$/g, ""));
          const at = parts.findIndex((part) => part === Calls.RUN || part === Calls.MARK);
          if (at < 0) continue;
          const [mark, , target = "", ...numbers] = parts.slice(at);
          const n = numbers.map(Number);
          const view = numbers.find((part) => part.startsWith("view="));
          const asked = view?.slice("view=".length).split(":")[0] ?? "";
          const viewed = asked === "" ? 0 : asked.split(",").length;
          const called = {
            target,
            args: n[0] ?? 0,
            result: n[1] ?? 0,
            bytes: n[6] ?? 0,
            viewed,
          };
          if (mark === Calls.RUN) nested.push(called);
          else components.push(called);
        }
        if (nested.some(({ target }) => target.includes("/nests:")))
          last = {
            nested,
            components,
            lines: Array.isArray(event.logLines) ? event.logLines.length : 0,
          };
      }
      return last;
    };
    const ratio = (high: number, low: number) => Math.round((high / Math.max(1, low)) * 10) / 10;

    const backed: { moved: boolean; written: number[] }[] = [];
    for (const moved of [false, true]) {
      const run = `backed-${Number(moved)}-${crypto.randomUUID().slice(0, 8)}`;
      stage = `backed ${run}`;
      await hosted.mutation(seed, { run, from: 0, count: 2, body: "a" });
      const stop = await watched(run, 2);
      await device.online(false);
      const rows: { _id: string }[] = await hosted.query(list, { run });
      if (rows[0] !== undefined)
        await hosted.mutation(retext, { id: rows[0]._id, ...(moved ? { body: "b" } : {}) });
      try {
        await device.mutation(peek, { run });
      } catch (error) {
        failures.push(`backed ${run}: the device's run threw ${String(error).slice(0, 400)}`);
      }
      stop();
      const since = await marks.fence(hosted);
      await device.online(true);
      await device.idle();
      await marks.fence(hosted);
      const written = marks
        .lines(since)
        .filter(
          (event) =>
            event.identifier === "embedded:push" &&
            !event.error &&
            !event.occInfo &&
            JSON.stringify(event.logLines ?? []).includes("nests:stamp"),
        )
        .map((event) => Number(record(event.usageStats)?.databaseWriteDocuments ?? 0));
      backed.push({ moved, written });
    }
    const [still, shifted] = backed.map(({ written }) => written.reduce((sum, n) => sum + n, 0));
    const storedBack = (shifted ?? 0) - (still ?? 0);
    console.log(
      `nested: backed: a push whose run read a row the deployment moved and never wrote it writes ${shifted} documents, ${still} where it did not move`,
    );
    if (backed.some(({ written }) => written.length !== 1) || storedBack < 1)
      failures.push(
        `backed: the row a run seated and never wrote is not stored back in its own push (${JSON.stringify(backed)})`,
      );

    const saved: Record<string, unknown>[] = [];
    for (const [name, reference] of [
      ["saves", saves],
      ["unheld", saves],
      ["keeps", keeps],
    ] as const) {
      const run = `${name}-${crypto.randomUUID().slice(0, 8)}`;
      stage = `saves ${run}`;
      if (name !== "keeps") await hosted.mutation(seed, { run, from: 0, count: CALLS, body: "a" });
      const stop = name === "saves" ? await watched(run, CALLS) : () => {};
      try {
        await device.mutation(reference, name === "keeps" ? { run, calls: CALLS } : { run });
      } catch (error) {
        failures.push(`${name} ${run}: the device's run threw ${String(error).slice(0, 400)}`);
      }
      stop();
      const whole = (rows: Nest[]) =>
        name === "keeps"
          ? rows.length === 2 * CALLS
          : rows.length === CALLS && rows.every(({ body }) => body === "a!");
      const rows = await settled<Nest[]>(run, list, { run }, whole);
      saved.push({ name, rows: rows?.length ?? 0, fault: device.fault });
      console.log(
        `nested: ${name} over ${CALLS} calls: the deployment has ${rows?.length ?? 0} rows; the device's fault ${device.fault}`,
      );
    }

    const spent: Record<string, number>[] = [];
    const carried: Record<string, Record<string, number>[]> = { fan: [], spread: [], saves: [] };
    const sequences: Record<string, { args: number[]; result: number[] }[]> = {
      fan: [],
      spread: [],
      saves: [],
    };
    const over: Record<string, unknown>[] = [];
    for (const [name, reference, scales] of [
      ["fan", fan, [CALLS, 10 * CALLS]],
      ["spread", spread, [CALLS, 10 * CALLS]],
      ["saves", saves, [SAVES, EDGE, REFUSED]],
    ] as const)
      for (const [at, calls] of scales.entries()) {
        const run = `${name}-${calls}-${crypto.randomUUID().slice(0, 8)}`;
        stage = `scale ${name} ${calls}`;
        await hosted.mutation(seed, { run, from: 0, count: calls, body: "a" });
        const stop = await watched(run, calls);
        await Promise.race([
          device.idle(),
          new Promise((resolve) => setTimeout(resolve, settleMs)),
        ]);
        const since = Date.now() / 1000;
        const ceiling = at === 2;
        const unwritten = (rows: readonly Nest[] | null | undefined) =>
          rows?.filter(({ body }) => body !== "a").length ?? 0;
        try {
          await device.mutation(reference, { run });
        } catch (error) {
          const typed =
            Reflect.get(Object(error), "code") === "EMBEDDED_INADMISSIBLE" &&
            Reflect.get(Object(error), "refusal") === "limitExceeded" &&
            String(error).includes(Limit.contexts());
          if (!ceiling || !typed)
            failures.push(
              `scale ${name} ${calls}: the device's run threw ${String(error).slice(0, 400)}`,
            );
          if (ceiling) {
            await Promise.race([
              device.idle(),
              new Promise((resolve) => setTimeout(resolve, settleMs)),
            ]);
            const there = unwritten(await hosted.query(list, { run }));
            const here = unwritten(await device.until<Nest[]>(list, { run }, () => true));
            over.push({ name, calls, typed, deployment: there, device: here });
            console.log(
              `nested: ${name} ${calls} calls: refused ${typed ? "typed" : "untyped"}; rows written: the deployment ${there}, the device ${here}; ${String(error).slice(0, 120)}`,
            );
            if (there + here > 0)
              failures.push(
                `scale ${name} ${calls}: the refused record wrote ${there} rows on the deployment and ${here} on the device`,
              );
          }
          continue;
        } finally {
          stop();
        }
        if (ceiling) {
          failures.push(
            `scale ${name} ${calls}: the device ran a record its ceiling of nested calls refuses`,
          );
          continue;
        }
        const rows = await settled<Nest[]>(
          run,
          list,
          { run },
          (rows) =>
            rows.every(({ body }) => body === "a!") &&
            (name === "saves" || rows[0]?.spent !== undefined),
        );
        if (name === "fan") spent.push(rows?.[0]?.spent ?? {});
        const ran =
          rows?.filter(({ body, spent }) =>
            name === "spread" ? spent?.n !== undefined : body === "a!",
          ).length ?? 0;
        const { nested, components, lines } = await logged(since);
        const made = nested.filter(({ target }) =>
          target.endsWith(name === "spread" ? "nests:stamp" : "nests:write"),
        );
        const args = made.reduce((sum, { args }) => sum + args, 0);
        const result = made.reduce((sum, { result }) => sum + result, 0);
        const views = components
          .filter(({ target }) => target.endsWith("fields/view"))
          .reduce((sum, { viewed }) => sum + viewed, 0);
        const cut = lines >= LINES;
        sequences[name]?.push({
          args: made.map(({ args }) => args),
          result: made.map(({ result }) => result),
        });
        carried[name]?.push({
          calls: ran,
          logged: made.length,
          lines,
          args,
          result,
          perCall: Math.round(args / Math.max(1, made.length)),
          perCallResult: Math.round(result / Math.max(1, made.length)),
          last: made.at(-1)?.args ?? 0,
          views,
        });
        console.log(
          `nested: ${name} ${calls} calls: ${ran} ran, ${made.length} logged in ${lines} lines${cut ? " (cut)" : ""}, ${views} field views, arguments ${args} B (${Math.round(args / Math.max(1, made.length))} a call, the last ${made.at(-1)?.args ?? 0}), answers ${result} B`,
        );
        if (ran !== calls)
          failures.push(
            `scale ${name} ${calls}: the deployment holds the writes of ${ran} of ${calls} nested calls`,
          );
        if (name === "spread" && views < calls)
          failures.push(
            `scale spread ${calls}: the run viewed ${views} of its ${calls} rows' fields${cut ? ` in a log cut at ${LINES} lines` : ""}`,
          );
      }
    const [low, high] = spent;
    const ratios: Record<string, number> = {};
    for (const metric of METRICS) {
      ratios[metric] = ratio(high?.[metric] ?? 0, low?.[metric] ?? 0);
      if ((ratios[metric] ?? 0) > LINEAR)
        failures.push(
          `scale: ${metric} grew ${ratios[metric]}x from ${CALLS} nested calls to ${10 * CALLS}`,
        );
    }
    for (const [name, [small, big]] of Object.entries(sequences))
      for (const metric of ["args", "result"] as const) {
        const from = small?.[metric] ?? [];
        const to = big?.[metric] ?? [];
        const common = Math.min(from.length, to.length);
        const sum = (bytes: number[]) => bytes.slice(0, common).reduce((all, one) => all + one, 0);
        const grew = ratio(sum(to), sum(from));
        const along = ratio(to.at(-1) ?? 0, to[0] ?? 0);
        ratios[`${name}.${metric}`] = grew;
        ratios[`${name}.${metric}.along`] = along;
        if (grew > LINEAR / 10)
          failures.push(
            `scale ${name}: the first ${common} nested calls' ${metric} bytes grew ${grew}x from ${carried[name]?.[0]?.calls} calls to ${carried[name]?.[1]?.calls}`,
          );
        if (along > LINEAR / 10)
          failures.push(
            `scale ${name}: a nested call's ${metric} bytes grew ${along}x from the first to the ${to.length}th of ${carried[name]?.[1]?.calls}`,
          );
      }

    stage = "chained";
    const chain = `chained-${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run: chain, from: 0, count: 2, body: "a" });
    const chainStop = await held(list, { run: chain });
    await device.idle();
    await counted("chained", chain);
    const before = device.pushes.error;
    try {
      await device.mutation(chained, { run: chain });
    } catch (error) {
      failures.push(`chained: the device's run threw ${String(error).slice(0, 400)}`);
    } finally {
      chainStop();
    }
    await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
    const wrote = (rows: readonly Nest[] | null | undefined) =>
      rows?.filter(({ body }) => body === "a!").length ?? 0;
    const there: Nest[] = await hosted.query(list, { run: chain });
    const here = await device.until<Nest[]>(list, { run: chain }, () => true);
    const refusal = device.pushes.error === before ? undefined : device.pushes.error;
    const chainedAt = { deployment: wrote(there), device: wrote(here), refusal };
    console.log(`nested: chained ${JSON.stringify(chainedAt)}`);
    if (
      !(chainedAt.deployment === 2 && chainedAt.device === 2) &&
      !(chainedAt.deployment === 0 && refusal?.startsWith("EMBEDDED_UNSUPPORTED") === true)
    )
      failures.push(
        `chained: the deployment holds ${chainedAt.deployment} of the chain's 2 writes, the device ${chainedAt.device}, refused ${String(refusal)}`,
      );

    /**
     * Whether the device lets `id` go once its page is dropped: each check follows a tick of its
     * core, in which the page answer at or after the write's commit releases the row
     * (docs/spec/sync/pages.yaml, Applied), the wait guarded only against a hang.
     */
    const lets = async (id: string): Promise<boolean> => {
      for (;;) {
        const ticked = device.ticked().then(() => true);
        if (!(await device.holds("nests", id))) return true;
        const guarded = new Promise<false>((resolve) => setTimeout(() => resolve(false), settleMs));
        if (!(await Promise.race([ticked, guarded]))) return false;
      }
    };
    stage = "barrier";
    const echoed = `barrier-${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run: echoed, from: 0, count: 1, body: "a" });
    await hosted.mutation(seed, { run: `${echoed}-away`, from: 0, count: 1, body: "a" });
    const [mine]: Nest[] = await hosted.query(list, { run: echoed });
    const [away]: Nest[] = await hosted.query(list, { run: `${echoed}-away` });
    const echoStop = await held(list, { run: echoed });
    await device.until<Nest[]>(list, { run: echoed }, (rows) => rows?.length === 1);
    let echoAt: {
      answered: boolean;
      read?: unknown;
      error?: string;
      left?: boolean;
      watched?: boolean;
    } = { answered: false };
    if (mine === undefined || away === undefined) failures.push("barrier: the seed wrote no rows");
    else {
      await device.mutation(touch, { id: mine._id });
      await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
      echoStop();
      const left = await lets(mine._id);
      wire.owed = 0;
      wire.echo = 0;
      wire.named = Lineage.ref("nests", mine._id, "body");
      const answered = await Promise.race([
        device.mutation(echo, { id: mine._id, into: away._id }).then(
          () => ({ answered: true }),
          (error: unknown) => ({ answered: true, error: String(error).slice(0, 400) }),
        ),
        new Promise<{ answered: false }>((resolve) =>
          setTimeout(() => resolve({ answered: false }), settleMs),
        ),
      ]);
      const [there]: Echoed[] = await hosted.query(list, { run: `${echoed}-away` });
      const watched = wire.owed > 0 && (wire.echo === 0 || wire.owed < wire.echo);
      echoAt = { ...answered, read: there?.spent?.read, left, watched };
    }
    console.log(`nested: barrier ${JSON.stringify(echoAt)}`);
    if (!echoAt.answered || echoAt.read !== "touched" || echoAt.left !== true)
      failures.push(
        `barrier: a call deferred past a write whose row its device let go once the push was answered read ${JSON.stringify(echoAt)}, not its device's "touched"`,
      );

    stage = "floating";
    const floated = `floating-${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run: floated, from: 0, count: 1, body: "a" });
    const floatStop = await held(list, { run: floated });
    await device.idle();
    await counted("floating", floated);
    const sent = device.pushes.error;
    try {
      await device.mutation(floating, { run: floated });
    } catch (error) {
      console.log(`nested: floating: the device's run threw ${String(error).slice(0, 400)}`);
    } finally {
      floatStop();
    }
    await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
    const [floatedRow]: Nest[] = await hosted.query(list, { run: floated });
    const floatedAt = {
      spent: floatedRow?.spent !== undefined,
      body: floatedRow?.body,
      refusal: device.pushes.error === sent ? undefined : device.pushes.error,
    };
    console.log(`nested: floating ${JSON.stringify(floatedAt)}`);
    if (floatedAt.spent || floatedAt.body !== "a")
      failures.push(
        `floating: a nested call's unhandled rejection left the deployment holding its run's writes: ${JSON.stringify(floatedAt)}`,
      );

    stage = "fifo";
    const ordered = `fifo-${crypto.randomUUID().slice(0, 8)}`;
    const fifoAt = { deployment: await hosted.mutation(fifo, { run: ordered }) };
    console.log(`nested: fifo ${JSON.stringify(fifoAt)}`);
    if (fifoAt.deployment !== 0)
      failures.push(
        `fifo: the deployment's nested query saw ${String(fifoAt.deployment)} rows of an insert its caller made after calling it`,
      );

    stage = "wide";
    const wide = `wide-${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run: wide, from: 0, count: WIDE, body: "a" });
    const wideStops: (() => void)[] = [];
    for (let n = 0; n < WIDE; n++) wideStops.push(await held(get, { run: wide, n }));
    await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
    const wideBefore = device.pushes.error;
    const wideSince = Date.now() / 1000;
    let wideThrew: string | undefined;
    try {
      await device.mutation(large, { run: wide, writes: WIDE });
    } catch (error) {
      wideThrew = String(error);
    } finally {
      for (const stop of wideStops) stop();
    }
    await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
    const wideRows: (Nest | null)[] = [];
    for (let n = 0; n < WIDE; n++) wideRows.push(await hosted.query(get, { run: wide, n }));
    const wideCalls = await logged(wideSince);
    const wideAt = {
      threw: wideThrew,
      error: device.pushes.error === wideBefore ? undefined : device.pushes.error,
      written: wideRows.filter((row) => row?.body.startsWith("a!") === true).length,
      contexts: wideCalls.nested.length + wideCalls.components.length,
      lines: wideCalls.lines,
    };
    console.log(`nested: wide ${JSON.stringify(wideAt)}`);
    if (wideAt.threw !== undefined || wideAt.error !== undefined || wideAt.written !== WIDE)
      failures.push(
        `wide: a record writing ${WIDE} rows' texts did not land whole: ${JSON.stringify(wideAt)}`,
      );

    const probe = async (text: number) => {
      const run = `large-${text}-${crypto.randomUUID().slice(0, 8)}`;
      stage = `large ${text} seed`;
      for (let n = 0; n < ROWS; n++) {
        // One text a transaction, a second apart, under the local backend's 4 MiB a second of writes.
        if (n > 0) await new Promise((resolve) => setTimeout(resolve, 1000));
        await hosted.mutation(seed, {
          run,
          from: n,
          count: 1,
          body: String.fromCharCode(97 + (n % 26)).repeat(text),
        });
      }
      stage = `large ${text} hold`;
      const stops: (() => void)[] = [];
      for (let n = 0; n < ROWS; n++) stops.push(await held(get, { run, n }));
      await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
      await counted(`large ${text}`, run);
      stage = `large ${text}`;
      const before = device.pushes.error;
      const since = Date.now() / 1000;
      let threw: string | undefined;
      try {
        await device.mutation(large, { run, writes: WRITTEN });
      } catch (error) {
        threw = String(error);
      } finally {
        for (const stop of stops) stop();
      }
      await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
      const rows: (Nest | null)[] = [];
      for (let n = 0; n < ROWS; n++) rows.push(await hosted.query(get, { run, n }));
      const { nested, components } = await logged(since);
      const row = text + 101;
      return {
        rows,
        threw,
        error: device.pushes.error === before ? undefined : device.pushes.error,
        failed: device.pushes.failed,
        plain: (ROWS + WRITTEN + 2) * row,
        read: Math.max(0, ...[...nested, ...components].map(({ bytes }) => bytes)),
        row,
        sources: components.map(
          ({ target, bytes }) => `${target.replace(Calls.COMPONENT, "")} ${bytes}`,
        ),
      };
    };
    const refused = await probe(TEXT);
    console.log(`nested: large ${TEXT} ${JSON.stringify({ ...refused, rows: undefined })}`);
    const ownRefusal = refused.threw?.includes(LIMITED.slice(LIMITED.indexOf("Too many"))) === true;
    if (refused.threw !== undefined && !ownRefusal)
      failures.push(`large: the device's run threw ${refused.threw.slice(0, 400)}`);
    if (!ownRefusal) {
      if (refused.failed > 0 || refused.error?.startsWith(LIMITED) !== true)
        failures.push(`large: the record was not refused as Convex refuses it; ${refused.error}`);
      const reads = Math.floor(refused.read / refused.row);
      const handed = Math.ceil((LIMITS.bytesRead - LIMITS.settleBytesRead) / refused.row);
      if (reads < handed)
        failures.push(
          `large: refused at ${refused.read} B read, ${reads} of the handler's own reads, where its ${handed}th crosses the limit its push hands it`,
        );
    }
    refused.rows.forEach((row, n) => {
      if (row?.body.endsWith("!") !== false) failures.push(`large: row ${n} was written`);
    });
    const landed = await probe(LANDING);
    if (landed.threw !== undefined)
      failures.push(`large ${LANDING}: the device's run threw ${landed.threw.slice(0, 400)}`);
    console.log(`nested: large ${LANDING} ${JSON.stringify({ ...landed, rows: undefined })}`);
    if (landed.error !== undefined || landed.rows[0]?.spent === undefined)
      failures.push(
        `large ${LANDING}: the record plain Convex lands at ${landed.plain} B read did not land: ${landed.error}`,
      );
    await device.destroy();
    await watcher.close();
    const ended = performance.now();
    clearTimeout(guard);

    const retained = ({ revisions }: { revisions?: unknown }) =>
      Array.isArray(revisions) ? revisions.length : 0;
    const happened = {
      heads: device.settled
        .filter(
          ({ outcome, function: name }) =>
            outcome === "applied" && !SAVING.has(String(name)) && name !== TURNED,
        )
        .reduce((sum, event) => sum + retained(event), 0),
      rejected: device.settled
        .filter(({ outcome, function: name }) => outcome === "rejected" && name !== TURNED)
        .reduce((sum, event) => sum + retained(event), 0),
    };
    const intended = { heads: 0, rejected: 0 };
    if (happened.heads + happened.rejected > 0)
      failures.push(
        `the runs settled as ${happened.heads} Heads and ${happened.rejected} rejected revisions, where none conflicts`,
      );

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "nested",
      phase: "once",
      ops: 22 * CALLS + 4,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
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
        intended,
        happened,
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
      stats: {
        calls: [CALLS, 10 * CALLS],
        shown: shown.cases,
        holds,
        spent,
        carried,
        over,
        ratios,
        siblings: reached,
        chained: chainedAt,
        floating: floatedAt,
        fifo: fifoAt,
        saved,
        backed: { pushes: backed, storedBack },
        large: { ROWS, WRITTEN, TEXT, LANDING, refused, landed },
      },
    };
    console.log(`nested: ${CALLS} calls spent ${JSON.stringify(low)}`);
    console.log(`nested: ${10 * CALLS} calls spent ${JSON.stringify(high)}`);
    console.log(`nested: ratios ${JSON.stringify(ratios)}`);
    for (const failure of failures) console.error(`nested: ${failure}`);
    const path = `${out}.backend.${scale}.nested.json`;
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
