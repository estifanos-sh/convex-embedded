import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { convexToJson, type Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/generated";
import { EmbeddedError } from "../src/lib/error";
import { fingerprint, hashDocument } from "../src/lib/hash";
import { record } from "../src/lib/record";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Pass } from "../../../docs/spec/queries/pagination.yaml";
import type { Answers } from "../../../docs/spec/sync/replication.yaml";
import type { Alone, Known, Standing } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("pulled:seed");
const set = makeFunctionReference<"mutation">("pulled:set");
const rows = makeFunctionReference<"query">("pulled:rows");
const gated = makeFunctionReference<"query">("pulled:gated");
const pieces = makeFunctionReference<"query">("pulled:pieces");
const pull = makeFunctionReference<"query">("embedded:pull");
const plainSeed = makeFunctionReference<"mutation">("controls:seed");
const plainRows = makeFunctionReference<"query">("controls:rows");

const TABLES = [10_000, 100_000];
const ASKED = [640, 4_096, 6_400];
const BYTES = 100;
const BATCH = 2_000;
const SAMPLES = 3;
const PIECE_ROWS = 24;
const PIECE_BYTES = 900_000;
const PIECE_WAIT_MS = 30_000;
const RERUN = [640, 6_400];
const WIDE_BYTES = 4_000;
const WIDE_BATCH = 2_000;

type Json = Record<string, unknown>;
type Page = { page: { n: number; body: string }[]; isDone: boolean };
type Row = { n: number; body: string } | null;
type Failure = { code: string | undefined; message: string };
type Sample = { ms: number; execution: number; documents: number; runs: number };

/**
 * The `pulled` product check: {@link Answers}, {@link Alone} and {@link Standing} on one device,
 * and the cost of a large pull ({@link Pass}) beside a true plain Convex query.
 *
 * 1. `open`: a device opens `pulled:gated`, whose run hits Convex's user timeout, beside a live
 *    query, with a replicated write pending: only `gated` reports, typed, the other answers and
 *    stays live, the write reaches the deployment, and replication never reads `error`.
 * 2. `idle`: the device's own settled writes send no read and report nothing.
 * 3. `reconnect`: the network dropping and returning asks the failed read once and reports nothing.
 * 4. `change`: the deployment fixing the row the run read answers the query.
 * 5. `held`: a page held and watched failing reports once and answers when fixed.
 * 6. `system`: a run hitting Convex's system timeout, a pull's 15 s failure, reports the same way.
 * 7. `piece`: a page past Convex's read limit splits, and its later piece refused while the first
 *    answers reports the refusal, never loading for good.
 * 8. `cost`: an `embedded:pull` open and a `controls:rows` read of the same layout at each size,
 *    interleaved, each past Convex's cache; and a device's own pull of each at the largest table.
 * 9. `rerun`: pages of 640 and 6,400 rows re-run and watched after one edit: pieces, transport
 *    argument bytes ({@link Known}), answer bytes and the plain query's.
 */
export class PulledCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    if (out === undefined) {
      console.error("pulled: the check reads the function log beside its report");
      process.exit(1);
    }
    const verdict = new Verdict(out, scale, "pulled");
    verdict.watch();
    let phase = "seed";
    const started = performance.now();
    const counts = { connects: 0, reads: 0 };
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the pulled check stalled past its guard at ${phase} after ${Math.round(performance.now() - started)} ms: ${JSON.stringify(counts)}`,
        ),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    // A cloud deployment writes at most 8 MiB a second: a seed past it waits out the second.
    const seeded = async (reference: typeof seed, args: Record<string, Value>): Promise<void> => {
      while (
        await hosted.mutation(reference, args).then(
          () => false,
          (error: unknown) => {
            if (String(error).includes("TooManyWrites")) return true;
            throw error;
          },
        )
      )
        await new Promise((resolve) => setTimeout(resolve, 1000));
    };
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const device = new Replica(join(stores, `pulled-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type === "Connect") counts.connects += 1;
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const kind = record(first?.request)?.kind;
            if (kind === "open" || kind === "rerun") counts.reads += 1;
          }
        },
      },
    });
    const statuses = new Set<string>();
    const taken = () => {
      const now = { ...counts };
      counts.connects = 0;
      counts.reads = 0;
      return now;
    };
    const failing = `${run}-failing`;
    const live = `${run}-live`;
    const held = `${run}-held`;
    const system = `${run}-system`;
    const written = `${run}-written`;
    for (const name of [failing, live, held, system, written])
      await hosted.mutation(seed, { run: name, from: 0, count: 1, bytes: 0 });
    await hosted.mutation(set, { run: failing, n: 0, body: "spin" });

    phase = "attach";
    await device.open(true);
    void device
      .reach((state) => state.replication.status === "error")
      .then((state) =>
        verdict.fail(`at ${phase} replication ended: ${JSON.stringify(state).slice(0, 600)}`),
      );
    await device.idle();
    const failures: string[] = [];
    phase = "cost";
    const table = `${run}-table`;
    const pullOf = (numItems: number, id: number) => ({
      request: {
        kind: "open",
        runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
        functionName: "pulled:rows",
        args: { run: table, paginationOpts: { numItems, cursor: null, id } },
      },
    });
    const plainOf = (numItems: number, id: number) => ({
      run: table,
      paginationOpts: { numItems, cursor: null, id },
    });
    let unique = 0;
    const sampled = async <Answer>(
      identifier: string,
      read: () => Promise<Answer>,
    ): Promise<{ sample: Sample; answer: Answer }> => {
      const since = await marks.fence(hosted);
      const begun = performance.now();
      const answer = await read();
      const ms = performance.now() - begun;
      await marks.fence(hosted);
      const events = marks
        .lines(since)
        .filter(
          (event) =>
            event.identifier === identifier &&
            event.componentPath == null &&
            event.cachedResult !== true,
        );
      return {
        answer,
        sample: {
          ms: Math.round(ms),
          execution: Math.round(
            1000 * events.reduce((sum, event) => sum + Number(event.executionTime ?? 0), 0),
          ),
          documents: events.reduce(
            (sum, event) => sum + Number(record(event.usageStats)?.databaseReadDocuments ?? 0),
            0,
          ),
          runs: events.length,
        },
      };
    };
    const median = (samples: Sample[]): Sample => {
      const sorted = [...samples].sort((a, b) => a.ms - b.ms);
      return sorted[Math.floor(sorted.length / 2)] ?? samples[0]!;
    };
    const table_rows: Json[] = [];
    let filled = 0;
    for (const size of TABLES) {
      phase = `seed ${size}`;
      for (; filled < size; filled += BATCH) {
        await seeded(seed, { run: table, from: filled, count: BATCH, bytes: BYTES });
        await seeded(plainSeed, { run: table, count: BATCH, bytes: BYTES, from: filled });
      }
      for (const asked of ASKED) {
        phase = `cost ${size} ${asked}`;
        const ours: Sample[] = [];
        const plain: Sample[] = [];
        let pieces = 0;
        let error: string | undefined;
        for (let at = 0; at < SAMPLES; at += 1) {
          try {
            const { sample, answer } = await sampled("embedded:pull", () =>
              hosted.query(pull, pullOf(asked, (unique += 1))),
            );
            ours.push(sample);
            pieces = ((record(answer)?.pages as unknown[] | undefined) ?? []).length;
          } catch (thrown) {
            error = String(thrown).slice(0, 200);
          }
          const { sample } = await sampled("controls:rows", () =>
            hosted.query(plainRows, plainOf(asked, (unique += 1))),
          );
          plain.push(sample);
        }
        const mine = ours.length > 0 ? median(ours) : undefined;
        const theirs = median(plain);
        table_rows.push({
          table: size,
          asked,
          embedded: mine,
          plain: theirs,
          pieces,
          error,
          ratio: mine === undefined ? undefined : +(mine.ms / Math.max(theirs.ms, 1)).toFixed(2),
        });
        if (error !== undefined) failures.push(`cost ${size} ${asked}: ${error}`);
        else if (mine?.documents !== undefined && mine.documents > asked * 1.01 + 16)
          failures.push(`cost ${size} ${asked}: ${mine.documents} documents`);
      }
    }

    phase = "rerun";
    const runtime = { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID };
    const bytesOf = (value: Value): number => JSON.stringify(convexToJson(value)).length;
    const items = (value: unknown): Json[] =>
      Array.isArray(value) ? value.map(record).filter((item) => item !== undefined) : [];
    const reran = async (on: string, asked: number): Promise<Json> => {
      const id = (unique += 1);
      const open = await sampled("embedded:pull", () =>
        hosted.query(pull, {
          request: {
            kind: "open",
            runtime,
            functionName: "pulled:rows",
            args: { run: on, paginationOpts: { numItems: asked, cursor: null, id } },
          },
        }),
      );
      const opened = record(open.answer);
      const [first] = items(opened?.pages);
      const [input] = items(opened?.spans);
      const changes = items(first?.changes);
      if (input === undefined || first === undefined)
        return { asked, error: `the open answered ${JSON.stringify(first).slice(0, 200)}` };
      const known = new ArrayBuffer(changes.length * 8);
      const prints = new Uint8Array(known);
      for (const [at, change] of changes.entries())
        prints.set(
          fingerprint(
            String(change.table),
            String(change.rowId),
            hashDocument(change.fields),
            [],
            [],
          ),
          at * 8,
        );
      const { dirty: _dirty, ...span } = input;
      await hosted.mutation(set, { run: on, n: Math.floor(asked / 2), body: `edited ${id}` });
      const rerun = { request: { kind: "rerun", runtime, ...span, known } };
      const watch = {
        request: {
          kind: "rows",
          runtime,
          ...span,
          known,
          ...(typeof first.resultHash === "string" ? { result: first.resultHash } : {}),
        },
      };
      const again = await sampled("embedded:pull", () => hosted.query(pull, rerun));
      const watched = await sampled("embedded:pull", () => hosted.query(pull, watch));
      const answered = items(record(again.answer)?.pages);
      const ran = answered.filter((page) => page.pending !== true).length;
      const plain = await sampled("controls:rows", () =>
        hosted.query(plainRows, { run: on, paginationOpts: { numItems: asked, cursor: null, id } }),
      ).then(
        ({ answer, sample }) => ({ bytes: bytesOf(answer), ...sample }),
        (thrown: unknown) => ({ error: String(thrown).slice(0, 200) }),
      );
      const pages = items(opened?.pages);
      return {
        asked,
        opened: pages.length,
        open: {
          ...open.sample,
          bytes: bytesOf(open.answer),
          rows: changes.length,
          pending: pages.filter((piece) => piece.pending === true).length,
        },
        pieces: ran,
        pending: answered.length - ran,
        prints: changes.length,
        known: prints.byteLength,
        arguments: {
          rerun: bytesOf(rerun),
          rows: bytesOf(watch),
          transports: ran * prints.byteLength,
        },
        results: { rerun: bytesOf(again.answer), rows: bytesOf(watched.answer) },
        split: record(watched.answer)?.split === true,
        rerun: again.sample,
        rows: watched.sample,
        plain,
      };
    };
    const reruns: Json[] = [];
    for (const asked of RERUN) reruns.push({ layout: BYTES, ...(await reran(table, asked)) });
    const wide = `${run}-wide`;
    phase = "rerun seed";
    for (let from = 0; from < Math.max(...RERUN); from += WIDE_BATCH) {
      await seeded(seed, { run: wide, from, count: WIDE_BATCH, bytes: WIDE_BYTES });
      await seeded(plainSeed, { run: wide, count: WIDE_BATCH, bytes: WIDE_BYTES, from });
    }
    phase = "rerun wide";
    for (const asked of RERUN) reruns.push({ layout: WIDE_BYTES, ...(await reran(wide, asked)) });
    console.log(`check pulled: rerun ${JSON.stringify(reruns)}`);
    writeFileSync(`${out}.backend.${scale}.pulled-rerun.json`, JSON.stringify(reruns, null, 2));

    console.log(`check pulled: cost ${JSON.stringify(table_rows)}`);
    writeFileSync(`${out}.backend.${scale}.pulled-cost.json`, JSON.stringify(table_rows, null, 2));

    const watching = (
      reference: typeof gated,
      args: Record<string, Value>,
    ): {
      last: unknown;
      errors: Failure[];
      reached(wanted: (value: unknown) => boolean): Promise<void>;
      failed(count: number): Promise<void>;
      stop: () => void;
    } => {
      const waiting: (() => void)[] = [];
      const wake = () => {
        for (const check of waiting.splice(0)) check();
      };
      const watch = {
        last: undefined as unknown,
        errors: [] as Failure[],
        reached: async (wanted: (value: unknown) => boolean): Promise<void> => {
          while (!wanted(watch.last)) await new Promise<void>((resolve) => waiting.push(resolve));
        },
        failed: async (count: number): Promise<void> => {
          while (watch.errors.length < count)
            await new Promise<void>((resolve) => waiting.push(resolve));
        },
        stop: () => {},
      };
      watch.stop = device.watch(
        reference,
        args,
        (answer) => {
          watch.last = answer;
          wake();
        },
        (error) => {
          const failure = {
            code: error instanceof EmbeddedError ? error.code : undefined,
            message: String(error).slice(0, 300),
          };
          const said = (text: string | undefined) => text?.replace(/\[Request ID: \w+\] /, "");
          if (said(watch.errors.at(-1)?.message) !== said(failure.message))
            watch.errors.push(failure);
          wake();
        },
      );
      return watch;
    };
    const status = () => JSON.stringify(device.state());
    const noted = () => statuses.add(String(record(record(device.state())?.replication)?.status));

    phase = "open";
    taken();
    const gate = watching(gated, { run: failing });
    const other = watching(gated, { run: live });
    await device.mutation(set, { run: written, n: 0, body: "landed" });
    await gate.failed(1);
    await other.reached((value) => record(value)?.n === 0);
    await device.idle();
    noted();
    const atOpen = { ...taken(), errors: gate.errors.length, error: gate.errors[0] };
    if (gate.errors[0]?.code !== "EMBEDDED_REPLICATION")
      failures.push(`open: the failed query reported ${JSON.stringify(gate.errors[0])}`);
    if (gate.last !== undefined) failures.push("open: the failed query answered a value");
    const landed = (await hosted.query(gated, { run: written })) as Row;
    if (landed?.body !== "landed")
      failures.push(`open: the pending write reached the deployment as ${JSON.stringify(landed)}`);
    await hosted.mutation(set, { run: live, n: 0, body: "changed" });
    await other.reached((value) => record(value)?.body === "changed");

    phase = "idle";
    for (let n = 0; n < operations; n += 1)
      await device.mutation(set, { run: written, n: 0, body: `own ${n}` });
    await device.idle();
    noted();
    const whileIdle = { ...taken(), errors: gate.errors.length };
    if (whileIdle.reads !== 0) failures.push(`idle: ${whileIdle.reads} reads went out`);
    if (whileIdle.errors !== 1) failures.push(`idle: ${whileIdle.errors} errors reported`);

    phase = "reconnect";
    await device.online(false);
    await device.online(true);
    await device.idle();
    await hosted.mutation(set, { run: live, n: 0, body: "again" });
    await other.reached((value) => record(value)?.body === "again");
    noted();
    const afterReconnect = { ...taken(), errors: gate.errors.length };
    if (afterReconnect.errors !== 1)
      failures.push(`reconnect: ${afterReconnect.errors} errors reported`);

    phase = "change";
    const changing = performance.now();
    await hosted.mutation(set, { run: failing, n: 0, body: "fixed" });
    const recovered = await Promise.race([
      gate.reached((value) => record(value)?.body === "fixed").then(() => "change"),
      new Promise<string>((resolve) => setTimeout(() => resolve("none"), 30_000)),
    ]);
    const afterChange = {
      on: recovered,
      ms: Math.round(performance.now() - changing),
      ...taken(),
      errors: gate.errors.length,
    };
    if (recovered !== "change") {
      phase = "change: reconnect";
      await device.online(false);
      await device.online(true);
      await gate.reached((value) => record(value)?.body === "fixed");
      failures.push("change: the failed read answered no change, only a reconnect");
    }
    await device.idle();
    noted();

    phase = "held";
    const page = watching(gated, { run: held });
    await page.reached((value) => record(value)?.n === 0);
    await device.idle();
    taken();
    await hosted.mutation(set, { run: held, n: 0, body: "spin" });
    await page.failed(1);
    await hosted.mutation(set, { run: live, n: 0, body: "beside" });
    await other.reached((value) => record(value)?.body === "beside");
    noted();
    const heldFailing = { ...taken(), errors: page.errors.length, error: page.errors[0] };
    if (page.errors[0]?.code !== "EMBEDDED_REPLICATION")
      failures.push(`held: the failed page reported ${JSON.stringify(page.errors[0])}`);
    await hosted.mutation(set, { run: held, n: 0, body: "fixed" });
    await page.reached((value) => record(value)?.body === "fixed");
    await device.idle();
    noted();
    const heldFixed = { ...taken(), errors: page.errors.length };

    phase = "system";
    await hosted.mutation(set, { run: system, n: 0, body: "system" });
    const timing = performance.now();
    const slow = watching(gated, { run: system });
    await device.mutation(set, { run: written, n: 0, body: "beside the failure" });
    await slow.failed(1);
    const systemMs = Math.round(performance.now() - timing);
    await device.idle();
    noted();
    const atSystem = {
      ms: systemMs,
      ...taken(),
      errors: slow.errors.length,
      error: slow.errors[0],
    };
    if (slow.errors[0]?.code !== "EMBEDDED_REPLICATION")
      failures.push(`system: the failed query reported ${JSON.stringify(slow.errors[0])}`);
    await hosted.mutation(set, { run: system, n: 0, body: "fixed" });
    await slow.reached((value) => record(value)?.body === "fixed");
    await device.idle();
    noted();
    phase = "piece";
    const split = `${run}-piece`;
    await hosted.mutation(seed, { run: `${split}:gate`, from: 0, count: 1, bytes: 0 });
    for (let from = 0; from < PIECE_ROWS; from += 4)
      await seeded(seed, { run: split, from, count: 4, bytes: PIECE_BYTES });
    const piece = watching(pieces, {
      run: split,
      paginationOpts: { numItems: PIECE_ROWS, cursor: null },
    });
    const within = async (event: Promise<void>): Promise<boolean> =>
      await Promise.race([
        event.then(() => true),
        new Promise<false>((resolve) => setTimeout(() => resolve(false), PIECE_WAIT_MS)),
      ]);
    const whole = await within(
      piece.reached((value) => (value as Page | undefined)?.page.length === PIECE_ROWS),
    );
    const shown = (piece.last as Page | undefined)?.page.length;
    let reported = false;
    if (whole) {
      await device.idle();
      await hosted.mutation(set, { run: `${split}:gate`, n: 0, body: "throw" });
      reported = await within(piece.failed(1));
      if (!reported)
        failures.push(`piece: a later piece's refusal reported nothing in ${PIECE_WAIT_MS} ms`);
    } else
      failures.push(
        `piece: the split page never showed its ${PIECE_ROWS} rows (${shown} shown, ${JSON.stringify(piece.errors[0])})`,
      );
    const atPiece = { whole, shown, reported, errors: piece.errors.length, error: piece.errors[0] };
    noted();
    if (statuses.size !== 1 || !statuses.has("online"))
      failures.push(`replication read ${[...statuses].join(", ")}, now ${status()}`);
    for (const watch of [gate, other, page, slow, piece]) watch.stop();

    phase = "device";
    const pulls: Json[] = [];
    for (const asked of ASKED) {
      const since = await marks.fence(hosted);
      const begun = performance.now();
      const reached = await device.until<Page>(
        rows,
        { run: table, paginationOpts: { numItems: asked, cursor: null, id: (unique += 1) } },
        (answer) => answer.page.length >= asked,
      );
      const ms = Math.round(performance.now() - begun);
      await marks.fence(hosted);
      const reads = marks
        .lines(since)
        .filter((event) => event.identifier === "embedded:pull" && event.componentPath == null);
      pulls.push({
        asked,
        rows: reached.page.length,
        ms,
        runs: reads.length,
        documents: reads.reduce(
          (sum, event) => sum + Number(record(event.usageStats)?.databaseReadDocuments ?? 0),
          0,
        ),
      });
      await device.idle();
    }

    phase = "change cost";
    const large = watching(rows, { run: table, paginationOpts: { numItems: 4_096, cursor: null } });
    await large.reached((value) => ((record(value)?.page as unknown[]) ?? []).length >= 4_096);
    await device.idle();
    const before = await marks.fence(hosted);
    await hosted.mutation(set, { run: table, n: 7, body: "edited" });
    await large.reached((value) =>
      ((record(value)?.page as { n: number; body: string }[]) ?? []).some(
        (row) => row.n === 7 && row.body === "edited",
      ),
    );
    await device.idle();
    await marks.fence(hosted);
    const changed = marks
      .lines(before)
      .filter(
        (event) =>
          event.identifier === "embedded:pull" &&
          event.componentPath == null &&
          event.cachedResult !== true,
      );
    const change = {
      runs: changed.length,
      documents: changed.reduce(
        (sum, event) => sum + Number(record(event.usageStats)?.databaseReadDocuments ?? 0),
        0,
      ),
      ms: Math.round(
        1000 * changed.reduce((sum, event) => sum + Number(event.executionTime ?? 0), 0),
      ),
    };
    large.stop();

    clearTimeout(guard);
    await device.destroy();
    marks.close();
    const report = {
      browser: "node",
      rows: [],
      scale,
      atOpen,
      whileIdle,
      afterReconnect,
      afterChange,
      heldFailing,
      atPiece,
      heldFixed,
      atSystem,
      statuses: [...statuses],
      cost: table_rows,
      pulls,
      change,
      check: { pass: failures.length === 0, failures },
    };
    const path = `${out}.backend.${scale}.pulled.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, JSON.stringify(report, null, 2));
    console.log(`check pulled: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check pulled: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}
