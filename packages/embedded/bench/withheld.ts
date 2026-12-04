import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { jsonToConvex, type Value } from "convex/values";

import { SignIn } from "../../../demos/notes/lib/signin";
import { EmbeddedError } from "../src/lib/error";
import { Paced } from "./paced";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Alone, Order, Owed, Stateless, Withheld } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("refused:seed");
const enroll = makeFunctionReference<"mutation">("signin:enroll");
const caller = makeFunctionReference<"query">("signin:read");
const pull = makeFunctionReference<"query">("embedded:pull");
const set = makeFunctionReference<"mutation">("refused:set");
const bump = makeFunctionReference<"mutation">("watch:bump");
const side = makeFunctionReference<"mutation">("watch:seed");
const rows = makeFunctionReference<"query">("refused:rows");

/** The body the `fixed` stage's first shrink leaves its row: 900,100 bytes of 1,000,100, so the run's 16,901,700 still pass 16 MiB. */
const SHRUNK = 900_000;

type Json = Record<string, unknown>;
type Row = { n: number; body: string };
type Counts = { connects: number; reads: number };
type Asked = { open?: Json; watch?: Json };

/**
 * The `withheld` product check: {@link Withheld} (an open its read refuses typed), Principles 3,
 * 5 and 8 on one device.
 *
 * 1. `heavy`: the device opens 15 queries of one 1 MB row each and a last of two, over the 17 rows
 *    the `alone` query reads whole (written once: Convex bounds a deployment to 8 MiB of writes a
 *    second), past what one Convex transaction may read together: each is its own read with its own budget ({@link Order}),
 *    so no query is refused, and the 16 reads answer every row.
 * 2. `alone`: the device opens a query whose run alone reads past the 16 MiB a Convex query may,
 *    beside two small ones: the first is refused `limitExceeded`, typed, once and with no rows, and
 *    the other two answer every row and no error ({@link Alone}): three reads.
 * 3. `idle`: the device writes `operations` rows of its own into another table, each settled: no
 *    read or connection goes out and the refused query answers nothing, for no event reopens it.
 *    A write to the table the refused query reads by a range would read back over its refusal until
 *    released (`docs/spec/queries/watches.yaml`, OwnWrites: the trade), which is no event's.
 * 4. `reconnected`: the network drops and returns while the query stays refused: the new session
 *    reports its refusal once more, on the query's standing watch with no read of its own,
 *    as Convex reports a failing query again in a new session ({@link Withheld}).
 * 5. `fixed`: the deployment shrinks one of the refused query's rows by a tenth, which runs it
 *    again past the same limit: it reports nothing, the reason its last ({@link Owed}). The network
 *    drops, every row shrinks while it is down, and it returns: the reconnect, the refused query's
 *    event, reads it once, and it answers every row. A first shrink to nothing would leave the
 *    run 16,002,004 bytes, inside the 16 MiB Convex reads and returns, so the standing watch
 *    answers it and no refusal follows.
 * 6. `forged`: a second device signed in as one caller holds `signin:read`, whose page is that
 *    caller's row; its open and its watch, taken off its wire, are sent again under another caller
 *    and signed out, as an open, a re-run, the watch and a `rows` read
 *    naming no row: none answers the row's id or the watch's fingerprints, while the same
 *    requests under the first caller do ({@link Stateless}).
 */
export class WithheldCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "withheld");
    const started = performance.now();
    const counts: Counts = { connects: 0, reads: 0 };
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the withheld check stalled past its guard at ${phase} after ${Math.round(performance.now() - started)} ms: ${JSON.stringify(counts)}`,
        ),
      guardMs,
    );
    let phase = "seed";
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `withheld-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type === "Connect") counts.connects += 1;
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind === "open" || request?.kind === "rerun") counts.reads += 1;
          }
        },
      },
    });
    await device.open(true);
    await device.idle();
    const taken = (): Counts => {
      const now = { ...counts };
      counts.connects = 0;
      counts.reads = 0;
      return now;
    };

    phase = "heavy";
    const over = `${run}-over`;
    const fats = Array.from({ length: 15 }, (_, n) => ({ name: `fat${n}`, from: n, count: 1 }));
    const last = { name: "last", from: 15, count: 2 };
    const paced = new Paced(hosted);
    for (let n = 0; n < 17; n += 1)
      await paced.mutation(seed, { run: over, count: 1, from: n, size: 1_000_000 });
    taken();
    const heavyErrors: string[] = [];
    const heavyRows = new Map<string, number>();
    let heavySettled = (): void => {};
    const heavyDone = new Promise<void>((resolve) => (heavySettled = resolve));
    const heavyCheck = () => {
      if (
        heavyErrors.length > 0 ||
        (heavyRows.get(last.name) === 2 && fats.every(({ name }) => heavyRows.get(name) === 1))
      )
        heavySettled();
    };
    const heavyStops = [...fats, last].map(({ name, from, count }) =>
      device.watch<Row[]>(
        rows,
        { run: over, from, count },
        (answer) => {
          heavyRows.set(name, answer.length);
          heavyCheck();
        },
        (error) => {
          heavyErrors.push(`${name}: ${String(error).slice(0, 200)}`);
          heavyCheck();
        },
      ),
    );
    await heavyDone;
    await device.idle();
    const atHeavy = taken();
    for (const halt of heavyStops) halt();

    phase = "alone";
    const small = [`${run}-s0`, `${run}-s1`];
    for (const name of small) await hosted.mutation(seed, { run: name, count: 3 });
    taken();
    const aloneErrors: {
      run: string;
      code: string | undefined;
      refusal: string | undefined;
      message: string;
      phase: string;
    }[] = [];
    const aloneRows = new Map<string, number>();
    let reported = Promise.resolve();
    let reportedSettled = (): void => {};
    let aloneSettled = (): void => {};
    const aloneDone = new Promise<void>((resolve) => (aloneSettled = resolve));
    const aloneCheck = () => {
      if (aloneErrors.length > 0 && small.every((name) => aloneRows.get(name) === 3))
        aloneSettled();
    };
    const aloneStops = [over, ...small].map((name) =>
      device.watch<Row[]>(
        rows,
        { run: name },
        (answer) => {
          aloneRows.set(name, answer.length);
          aloneCheck();
        },
        (error) => {
          aloneErrors.push({
            run: name,
            code: error instanceof EmbeddedError ? error.code : undefined,
            refusal: error instanceof EmbeddedError ? error.refusal : undefined,
            message: error instanceof Error ? error.message : String(error),
            phase,
          });
          if (phase === "reconnected") reportedSettled();
          aloneCheck();
        },
      ),
    );
    reported = new Promise<void>((resolve) => (reportedSettled = resolve));
    await aloneDone;
    await device.idle();
    const atAlone = taken();
    const aloneAnswered = aloneRows.get(over);

    phase = "idle";
    for (let n = 0; n < operations; n += 1) {
      await device.mutation(side, { run: `${run}:side`, count: 1, bytes: 16, from: n });
      await device.idle();
    }
    const whileIdle = taken();
    const errorsWhileIdle = aloneErrors.length;
    const answeredWhileIdle = aloneRows.get(over);

    phase = "reconnected";
    device.network.cut();
    device.network.raise();
    await reported;
    await device.idle();
    const afterReconnect = taken();
    const errorsAfterReconnect = aloneErrors.filter((error) => error.phase === phase).length;

    phase = "fixed";
    await hosted.mutation(set, { run: over, n: 0, body: "x".repeat(SHRUNK) });
    device.network.cut();
    for (let n = 0; n < 17; n += 1) await hosted.mutation(set, { run: over, n, body: "x" });
    device.network.raise();
    const fixed = await device.until<Row[]>(rows, { run: over }, (answer) => answer.length === 17);
    await device.idle();
    const afterFix = taken();
    for (const halt of aloneStops) halt();
    await device.close();

    phase = "forged";
    const forged = await this.forged(url, join(stores, `withheld-${run}-signed.db`), run);
    clearTimeout(guard);

    const failures = [
      ...(heavyErrors.length === 0 ? [] : [`the heavy batch refused ${heavyErrors.join("; ")}`]),
      ...(heavyRows.get(last.name) === 2
        ? []
        : [`the last open answered ${heavyRows.get(last.name)} rows`]),
      ...(atHeavy.reads === fats.length + 1
        ? []
        : [`the heavy opens took ${JSON.stringify(atHeavy)}, not one read each`]),
      ...(aloneErrors.every(
        (error, at) =>
          error.run === over &&
          error.code === "EMBEDDED_INADMISSIBLE" &&
          error.refusal === "limitExceeded" &&
          (at === 0
            ? error.phase === "alone"
            : (error.phase === "reconnected") === (error.message === aloneErrors[at - 1]?.message)),
      ) &&
      aloneErrors.length > 0 &&
      aloneErrors.filter((error) => error.phase === "alone").length === 1 &&
      aloneAnswered === undefined
        ? []
        : [
            `the batch reported ${JSON.stringify(aloneErrors)}, not the first open's refusal once, then only another reason`,
          ]),
      ...(atAlone.reads === small.length + 1
        ? []
        : [`the alone opens took ${JSON.stringify(atAlone)}, not one read each`]),
      ...(errorsWhileIdle === 1 && answeredWhileIdle === undefined
        ? []
        : [
            `the refused query reported ${errorsWhileIdle} refusals and answered ${answeredWhileIdle} rows while idle`,
          ]),
      ...(errorsAfterReconnect === 1 && afterReconnect.reads === 0
        ? []
        : [
            `the reconnect reported ${errorsAfterReconnect} refusals after ${JSON.stringify(afterReconnect)}, not the refusal once more on the standing watch alone`,
          ]),
      ...(whileIdle.reads + whileIdle.connects === 0
        ? []
        : [`the refused query went out with no event: ${JSON.stringify(whileIdle)}`]),
      ...(afterFix.reads === 1 && afterFix.connects === 1
        ? []
        : [`the reconnect took ${JSON.stringify(afterFix)}, not one connection and one read`]),
      ...(fixed.length === 17 ? [] : [`the fixed query answered ${fixed.length} rows`]),
      ...forged.failures,
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      atHeavy,
      heavyErrors,
      atAlone,
      aloneErrors,
      idleWrites: operations,
      whileIdle,
      afterReconnect,
      afterFix,
      forged: forged.answered,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.withheld.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check withheld: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check withheld: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }

  /** The `forged` phase: what each request a signed-in device sent answers under other callers. */
  private async forged(
    url: string,
    store: string,
    run: string,
  ): Promise<{ failures: string[]; answered: Record<string, boolean[]> }> {
    const hosted = new ConvexHttpClient(url);
    const owner = String(await hosted.mutation(enroll, { run: `${run}-owner` }));
    const other = String(await hosted.mutation(enroll, { run: `${run}-other` }));
    const asked: Asked = {};
    let watched = (): void => undefined;
    const following = new Promise<void>((resolve) => {
      watched = resolve;
    });
    const signed = new Replica(store, url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind === "open" && request.functionName === "signin:read")
              asked.open ??= first;
            if (request?.kind === "rows" && request.query === "signin:read") {
              asked.watch ??= first;
              watched();
            }
          }
        },
      },
    });
    await signed.open(true);
    const admitted = await new Promise<boolean>((resolve) =>
      signed.auth(
        async () => await new SignIn(owner).token(performance.timeOrigin + performance.now()),
        resolve,
      ),
    );
    await signed.hold(caller, {}, (answer) => JSON.stringify(answer).includes(owner));
    await signed.idle();
    await hosted.mutation(bump, { run: `${run}-owner`, n: 0, body: "changed" });
    await signed.until(caller, {}, (answer) => JSON.stringify(answer).includes("changed"));
    await following;
    await signed.idle();
    await signed.destroy();
    const { open, watch } = asked;
    if (!admitted || open === undefined || watch === undefined)
      return {
        failures: [`forged: the signed-in device sent no open and watch of its caller's page`],
        answered: {},
      };
    const rebuilt = (args: Json, request: Json): Value =>
      jsonToConvex(JSON.parse(JSON.stringify({ ...args, request })));
    const followed = watch.request as Json;
    const { owed: _owed, known: _known, result: _result, ...span } = followed;
    const requests = {
      open: rebuilt(open, open.request as Json),
      rerun: rebuilt(watch, { ...span, kind: "rerun", known: { $bytes: "" } }),
      watch: rebuilt(watch, followed),
      rows: rebuilt(watch, { ...span, kind: "rows", known: { $bytes: "" } }),
    };
    const shown = (answer: unknown): string =>
      JSON.stringify(answer, (_, value: unknown) =>
        value instanceof ArrayBuffer ? Buffer.from(value).toString("hex") : value,
      );
    const callers = { owner, other, signedOut: undefined };
    const answered: Record<string, boolean[]> = {};
    const prints: Record<string, string[]> = {};
    for (const [name, subject] of Object.entries(callers)) {
      const client = new ConvexHttpClient(url);
      if (subject !== undefined)
        client.setAuth(await new SignIn(subject).token(performance.timeOrigin + performance.now()));
      const answers = await Promise.all(
        Object.values(requests).map(async (args) => shown(await client.query(pull, args))),
      );
      answered[name] = answers.map((text) => text.includes(owner));
      prints[name] = answers;
    }
    const failures: string[] = [];
    const kinds = Object.keys(requests);
    for (const [at, kind] of kinds.entries()) {
      const own = prints.owner?.[at] ?? "";
      if (kind === "watch") {
        for (const name of ["other", "signedOut"])
          if (prints[name]?.[at] === own)
            failures.push(`forged: the ${kind} answered ${name} the owner's fingerprints`);
        continue;
      }
      if (answered.owner?.[at] !== true)
        failures.push(`forged: the ${kind} answered its own caller no row`);
      for (const name of ["other", "signedOut"])
        if (answered[name]?.[at] === true)
          failures.push(`forged: the ${kind} answered ${name} the owner's row`);
    }
    return { failures, answered };
  }
}
