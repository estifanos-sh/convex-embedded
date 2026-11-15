import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import type { Untyped } from "../../../docs/spec/sync/push.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const page = makeFunctionReference<"query">("papers:page");

export interface Sent {
  readonly id: number;
  readonly records: number;
  readonly bytes: number;
  readonly at: number;
  readonly wall: number;
  answered: number | undefined;
  failed: string | undefined;
  ms: number | undefined;
}

/** The batch calls a device's socket carried ({@link Untyped}). */
export class PushWire {
  constructor(private readonly keep = false) {}

  readonly calls: Sent[] = [];
  /** The records of each call sent, kept when `keep` is set, for a count of what their bytes are. */
  readonly records: unknown[][] = [];
  readonly #open = new Map<number, Sent>();

  sent(text: string): void {
    const frame = PushWire.parse(text);
    if (frame?.type !== "Mutation" || frame.udfPath !== "embedded:push") return;
    const args = Array.isArray(frame.args) ? PushWire.parse(frame.args[0]) : undefined;
    const request = PushWire.parse(args?.request);
    if (request?.kind !== "batch" || typeof frame.requestId !== "number") return;
    const call: Sent = {
      id: frame.requestId,
      records: Array.isArray(request.records) ? request.records.length : 0,
      bytes: text.length,
      at: performance.now(),
      wall: Date.now() / 1000,
      answered: undefined,
      failed: undefined,
      ms: undefined,
    };
    this.calls.push(call);
    if (this.keep && Array.isArray(request.records)) this.records.push(request.records);
    this.#open.set(call.id, call);
  }

  received(text: string): void {
    const frame = PushWire.parse(text);
    if (frame?.type !== "MutationResponse" || typeof frame.requestId !== "number") return;
    const call = this.#open.get(frame.requestId);
    if (call === undefined) return;
    this.#open.delete(call.id);
    call.ms = performance.now() - call.at;
    if (frame.success !== true) {
      call.failed = String(frame.result).slice(0, 160);
      return;
    }
    const answers = PushWire.parse(frame.result)?.answers;
    call.answered = Array.isArray(answers) ? answers.length : 0;
  }

  private static parse(value: unknown): Record<string, unknown> | undefined {
    try {
      const parsed: unknown = typeof value === "string" ? JSON.parse(value) : value;
      return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)
        ? (parsed as Record<string, unknown>)
        : undefined;
    } catch {
      return undefined;
    }
  }
}

const quantile = (values: readonly number[], at: number): number => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * at))] ?? 0;
};
const spread = (values: readonly number[]) => ({
  n: values.length,
  p50: quantile(values, 0.5),
  max: Math.max(0, ...values),
});

interface Run {
  readonly target: string;
  readonly args: number;
  readonly result: number;
  readonly tailsIn: number;
  readonly tailsOut: number;
  readonly queries: number;
  readonly documents: number;
  readonly bytes: number;
}

interface Completion {
  readonly ended: number;
  readonly ms: number;
  readonly userMs: number;
  readonly retried: boolean;
  readonly logged: number;
  readonly overflow: boolean;
  readonly runs: readonly Run[];
  readonly components: Record<string, { calls: number; args: number; tails: number }>;
  readonly read: number;
  readonly readBytes: number;
  readonly written: number;
  readonly writeBytes: number;
  readonly returned: number;
}

export class PushCalls {
  static completions(events: readonly Record<string, unknown>[]): Completion[] {
    const out: Completion[] = [];
    for (const event of events) {
      if (event.identifier !== "embedded:push") continue;
      const lines = Array.isArray(event.logLines)
        ? (event.logLines as Record<string, unknown>[])
        : [];
      const texts = lines.map((line) =>
        Array.isArray(line.messages) ? (line.messages as string[]) : [],
      );
      if (!texts.some((text) => text.some((part) => part.includes("fields/push")))) continue;
      const runs: Run[] = [];
      const components: Completion["components"] = {};
      for (const text of texts) {
        const at = text.findIndex((part) => /embedded-bench-(run|call)'/.test(part));
        if (at < 0) continue;
        const [, kind, target, ...numbers] = text.slice(at);
        const n = numbers.map(Number);
        if (text[at]!.includes("-run") && kind === "'mutation'")
          runs.push({
            target: String(target),
            args: n[0] ?? 0,
            result: n[1] ?? 0,
            tailsIn: n[2] ?? 0,
            tailsOut: n[3] ?? 0,
            queries: n[4] ?? 0,
            documents: n[5] ?? 0,
            bytes: n[6] ?? 0,
          });
        else if (text[at]!.includes("-call")) {
          const name = String(target)
            .replace(/.*childComponent\//, "")
            .replace(/'$/, "");
          const held = (components[name] ??= { calls: 0, args: 0, tails: 0 });
          held.calls += 1;
          held.args += n[0] ?? 0;
          held.tails += n[2] ?? 0;
        }
      }
      const usage = (event.usageStats ?? {}) as Record<string, number>;
      out.push({
        ended: Number(event.timestamp ?? 0),
        ms: Number(event.executionTime ?? 0) * 1000,
        userMs: Number(event.userExecutionTime ?? 0) * 1000,
        retried: event.occInfo !== null && event.occInfo !== undefined,
        logged: lines.length,
        overflow: lines.length >= 256,
        runs,
        components,
        read: usage.databaseReadDocuments ?? 0,
        readBytes: usage.databaseReadBytes ?? 0,
        written: usage.databaseWriteDocuments ?? 0,
        writeBytes: usage.databaseWriteBytes ?? 0,
        returned: Number(event.returnBytes ?? 0),
      });
    }
    return out;
  }

  static report(wire: PushWire, events: readonly Record<string, unknown>[]) {
    const done = PushCalls.completions(events).filter((held) => !held.retried);
    const calls = wire.calls.filter((call) => call.records > 0);
    const rows = calls.map((call) => {
      const ran = done.find(
        (held) => held.ended >= call.wall && held.ended <= call.wall + (call.ms ?? 0) / 1000,
      );
      return {
        records: call.records,
        argBytes: call.bytes,
        answered: call.answered ?? 0,
        failed: call.failed,
        roundTripMs: Math.round(call.ms ?? 0),
        executionMs: Math.round(ran?.ms ?? 0),
        userMs: Math.round(ran?.userMs ?? 0),
        read: ran?.read ?? 0,
        written: ran?.written ?? 0,
        readBytes: ran?.readBytes ?? 0,
        writeBytes: ran?.writeBytes ?? 0,
        returned: ran?.returned ?? 0,
        loggedRuns: ran?.runs.length ?? 0,
        overflow: ran?.overflow ?? false,
        lastRun: ran?.runs.at(-1),
        tailBytes: ran?.runs.reduce((sum, run) => sum + run.tailsIn, 0) ?? 0,
        components: ran?.components ?? {},
      };
    });
    const largest = rows.reduce((best, row) => (row.records > best.records ? row : best), rows[0]!);
    const slowest = rows.reduce(
      (best, row) => (row.executionMs > best.executionMs ? row : best),
      rows[0]!,
    );
    if (rows.length === 0) throw new Error("callsize: the device sent no push call");
    return {
      calls: rows.length,
      completions: done.length,
      failed: rows.filter((row) => row.failed !== undefined).length,
      alone: rows.filter((row) => row.records === 1).length,
      cut: rows.filter((row) => row.failed === undefined && row.answered < row.records).length,
      records: spread(rows.map((row) => row.records)),
      executionMs: spread(rows.map((row) => row.executionMs)),
      userMs: spread(rows.map((row) => row.userMs)),
      argBytes: spread(rows.map((row) => row.argBytes)),
      tailBytesLogged: spread(rows.map((row) => row.tailBytes)),
      lastQueries: spread(rows.map((row) => row.lastRun?.queries ?? 0)),
      largest,
      slowest,
      all: rows.map((row) => [
        row.records,
        row.answered,
        row.executionMs,
        row.failed ? 1 : 0,
        row.userMs,
      ]),
    };
  }
}

const KEYS = 400;
const MARKS = 0x4e00;

export class CallSizeCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`callsize: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    if (out === undefined) {
      console.error("callsize: the check reads the function log beside its report");
      process.exit(1);
    }
    const keys = Math.max(KEYS, operations);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const wire = new PushWire();
    const device = new Replica(join(stores, `callsize-${run}`, "store.db"), url, {
      taps: { sent: (text) => wire.sent(text), received: (text) => wire.received(text) },
    });
    await device.open(true);
    await device.idle();
    stage = "seed";
    const paper = String(await hosted.mutation(create, { run }));
    const block = String(await hosted.mutation(insert, { paper, after: null, text: "" }));
    const args = { paper, paginationOpts: { numItems: 100, cursor: null } };
    device.watch(page, args, () => {});
    await device.until(page, args, () => true);
    await device.idle();
    stage = "offline";
    await device.online(false);
    let text = "";
    for (let at = 0; at < keys; at += 1) {
      const base = text;
      text += String.fromCodePoint(MARKS + at);
      await device.mutation(type, { id: block, text, base });
    }
    stage = "drain";
    const since = Date.now() / 1000;
    const begun = performance.now();
    wire.calls.length = 0;
    await device.online(true);
    await device.idle();
    const drained = performance.now() - begun;
    stage = "read";
    await marks.fence(hosted);
    const report = PushCalls.report(wire, marks.lines(since));
    const held = (await hosted.query(page, args)) as { page: { content: { text: string } }[] };
    const there = held.page[0]?.content.text ?? "";
    if (Array.from(there).length !== keys)
      failures.push(`the deployment holds ${Array.from(there).length} of ${keys} keystrokes`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "callsize",
      phase: "once",
      ops: keys,
      ms: drained,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const path = `${out}.backend.${scale}.callsize.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(
      path,
      JSON.stringify(
        {
          rows: [row],
          timed: [started / 1000, performance.now() / 1000],
          keys,
          drainMs: drained,
          check: { pass: failures.length === 0, failures },
          report,
        },
        null,
        2,
      ),
    );
    console.info(
      `check callsize: ${JSON.stringify({ keys, drainMs: Math.round(drained), ...report, all: undefined })}`,
    );
    clearTimeout(guard);
    await device.destroy();
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
