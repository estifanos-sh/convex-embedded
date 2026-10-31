import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import { type Json, record } from "./runner/json.ts";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Ack, CatchUp, Held } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const window = makeFunctionReference<"query">("watch:window");

const BODY = 200;
/** Rows a seed mutation writes, within Convex's writes a transaction. */
const SEED = 1000;
/** Hosted writes to rows no held page reads, in `demand`. */
const CHURN = 100;

type Row = { n: number; body: string };

/**
 * The spike89 counts (`~/dev/.rifts/convex-embedded/arch/spike89.md`), one device holding windows
 * of a table of `scale` rows, each window a tenth of it (`P`), its timed part counted by what the
 * device received and sent and, beside it in run.ts's report, what the deployment ran:
 * - `demand`: the device holds three windows; the deployment rewrites `CHURN` rows outside them,
 *   then one inside the third (the sentinel, after which no answer of the churn can still come).
 * - `overlap-open`: holding `[0, P)`, the device opens `[P/2, 3P/2)`, half of whose rows it holds.
 * - `overlap-change`: holding both, the deployment rewrites a row both read.
 * - `reopen`: holding `[0, P)`, the device stops its watch of the window and watches it again at
 *   once, and the window answers a hosted change; closes with the watch open and reopens online,
 *   and the window answers again ({@link Held} and {@link CatchUp}); then it closes, the deployment rewrites a held row, and the reopened watch
 *   answers the change. Its counts are all three's.
 */
export class DemandCheck {
  constructor(
    private readonly setting: Setting,
    private readonly workload: string,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, this.workload);
    let stage = "seed";
    const guard = setTimeout(
      () =>
        verdict.fail(
          `${this.workload} stalled past its guard at ${stage}: ${JSON.stringify(device.state())}`,
        ),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const page = Math.floor(scale / 10);
    const hosted = new ConvexHttpClient(url);
    for (let from = 0; from < scale; from += SEED)
      await hosted.mutation(seed, { run, count: Math.min(SEED, scale - from), bytes: BODY, from });
    const counts = { frames: 0, received: 0, sent: 0, bodies: 0, bodyBytes: 0, held: 0 };
    const bodies: number[] = [];
    /** Frames received and sent in each stage of the timed part. */
    const stages = new Map<string, { received: number; sent: number }>();
    const traffic = new Traffic();
    const tally = () => {
      const held = stages.get(stage) ?? { received: 0, sent: 0 };
      stages.set(stage, held);
      return held;
    };
    const path = join(stores, `demand-${run}.db`);
    const taps = {
      sent: (text: string) => {
        counts.sent += text.length;
        tally().sent += 1;
        traffic.sent(stage, text);
      },
      received: (text: string) => {
        counts.frames += 1;
        tally().received += 1;
        counts.received += text.length;
        traffic.received(stage, text);
        DemandCheck.bodies(JSON.parse(text), (fields) => {
          counts.bodies += 1;
          counts.bodyBytes += JSON.stringify(fields).length;
          if (typeof fields.n === "number") bodies.push(fields.n);
        });
      },
    };
    const device = new Replica(path, url, { taps });
    stage = "setup";
    await device.open(true);
    const span = (lo: number, hi: number) => ({ run, lo, hi });
    const hold = async (lo: number, hi: number) => {
      device.watch(window, span(lo, hi), () => {});
      await device.until<Row[]>(window, span(lo, hi), (rows) => rows.length === hi - lo);
    };
    const shows = (lo: number, hi: number, n: number, body: string) =>
      device.until<Row[]>(window, span(lo, hi), (rows) =>
        rows.some((row) => row.n === n && row.body === body),
      );
    const changed = (n: number) => `changed:${n}:`.padEnd(BODY, "y");
    let heldBefore: (n: number) => boolean = () => false;
    let started = 0;
    const begin = async () => {
      await device.idle();
      Object.assign(counts, { frames: 0, received: 0, sent: 0, bodies: 0, bodyBytes: 0 });
      bodies.length = 0;
      stages.clear();
      stage = "timed";
      started = Date.now();
    };
    if (this.workload === "demand") {
      for (let k = 0; k < 3; k += 1) await hold(k * page, (k + 1) * page);
      await begin();
      const outside = scale - 3 * page;
      for (let i = 0; i < CHURN; i += 1) {
        const n = 3 * page + ((i * 7919) % outside);
        await hosted.mutation(bump, { run, n, body: changed(n) });
      }
      const sentinel = 2 * page + 1;
      await hosted.mutation(bump, { run, n: sentinel, body: changed(sentinel) });
      await shows(2 * page, 3 * page, sentinel, changed(sentinel));
      await traffic.acked(1);
      await device.idle();
    } else if (this.workload === "overlap-open") {
      await hold(0, page);
      heldBefore = (n) => n < page;
      await begin();
      await hold(page / 2, page + page / 2);
      await device.idle();
    } else if (this.workload === "reopen") {
      stage = "hold";
      const stop = device.watch(window, span(0, page), () => {});
      await device.until<Row[]>(window, span(0, page), (rows) => rows.length === page);
      await begin();
      stage = "rewatch";
      stop();
      await hold(0, page);
      const first = Math.floor(page / 4);
      await hosted.mutation(bump, { run, n: first, body: changed(first) });
      await shows(0, page, first, changed(first));
      await traffic.acked(1);
      await device.idle();
      stage = "reopen";
      await device.close();
      await device.open(true);
      await hold(0, page);
      await device.idle();
      stage = "reopen changed";
      await device.close();
      const n = Math.floor(page / 2);
      await hosted.mutation(bump, { run, n, body: changed(n) });
      await device.open(true);
      device.watch(window, span(0, page), () => {});
      await shows(0, page, n, changed(n));
      await traffic.acked(1);
      await device.idle();
    } else if (this.workload === "overlap-change") {
      await hold(0, page);
      await hold(page / 2, page + page / 2);
      await begin();
      const n = Math.floor((3 * page) / 4);
      await hosted.mutation(bump, { run, n, body: changed(n) });
      await shows(0, page, n, changed(n));
      await shows(page / 2, page + page / 2, n, changed(n));
      await traffic.acked(2);
      await device.idle();
    }
    const ended = Date.now();
    counts.held = bodies.filter(heldBefore).length;
    await device.close();
    clearTimeout(guard);
    const report = {
      browser: "node",
      rows: [],
      scale,
      page,
      body: BODY,
      workload: this.workload,
      ...counts,
      stages: Object.fromEntries(stages),
      frames: traffic.report(),
      sequence: traffic.sequence,
      timed: [started / 1000, ended / 1000],
      check: { pass: true, failures: [] },
    };
    console.log(JSON.stringify(report));
    if (out !== undefined) {
      const file = `${out}.backend.${scale}.${this.workload}.json`;
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, JSON.stringify(report, null, 2));
    }
  }

  /** Each row body a frame carries: a `put` change's fields, or each change of a page's rows. */
  private static bodies(value: unknown, found: (fields: Json) => void): void {
    if (Array.isArray(value)) {
      for (const item of value) DemandCheck.bodies(item, found);
      return;
    }
    if (!record(value)) return;
    if (value.op === "put" && typeof value.plainHash === "string") {
      found(record(value.fields) ? value.fields : {});
      return;
    }
    if (Array.isArray(value.changes) && value.plain !== undefined) {
      for (const change of value.changes)
        found(record(change) && record(change.fields) ? change.fields : {});
      return;
    }
    for (const item of Object.values(value)) DemandCheck.bodies(item, found);
  }
}

/**
 * Each frame the device sent and received, by stage and kind: a mutation or query by its
 * `request.kind`, an answer by the kind of what it answers and what it carries, so a page run, an
 * ack or a hold is told apart by frame type rather than inferred from execution order.
 */
class Traffic {
  private readonly queries = new Map<number, string>();
  private readonly mutations = new Map<number, string>();
  private readonly frames = new Map<string, { frames: number; bytes: number }>();
  /** Every frame past the setup, in order: its stage, direction, kind and bytes. */
  readonly sequence: string[] = [];
  /** Pages acknowledged whose transition to their commit has not arrived yet. */
  private owed = 0;
  /** Pages acknowledged and followed by their transition, not yet waited for. */
  private settled = 0;
  private waiter: { count: number; done: () => void } | undefined;

  /**
   * Resolves once `count` more pages are acknowledged and the transition to each ack's commit has
   * arrived, which carries any page run the ack's write caused: `idle` does not wait for an ack.
   */
  async acked(count: number): Promise<void> {
    await new Promise<void>((done) => {
      this.waiter = { count, done };
      this.settle();
    });
  }

  private settle(): void {
    const waiter = this.waiter;
    if (waiter === undefined || this.settled < waiter.count) return;
    this.settled -= waiter.count;
    this.waiter = undefined;
    waiter.done();
  }

  report(): Record<string, { frames: number; bytes: number }> {
    return Object.fromEntries([...this.frames].sort(([a], [b]) => a.localeCompare(b)));
  }

  sent(stage: string, text: string): void {
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    const labels: string[] = [];
    if (frame.type === "ModifyQuerySet" && Array.isArray(frame.modifications)) {
      for (const change of frame.modifications) {
        if (!record(change)) continue;
        if (change.type === "Add" && typeof change.queryId === "number") {
          const kind = Traffic.kind(change.udfPath, change.args);
          this.queries.set(change.queryId, kind);
          labels.push(`add ${kind}`);
        } else if (change.type === "Remove" && typeof change.queryId === "number")
          labels.push(`remove ${this.queries.get(change.queryId) ?? "?"}`);
      }
    } else if (frame.type === "Mutation" && typeof frame.requestId === "number") {
      const kind = Traffic.kind(frame.udfPath, frame.args);
      this.mutations.set(frame.requestId, kind);
      labels.push(`mutation ${kind}`);
    } else labels.push(String(frame.type));
    this.count(`${stage} > ${labels.join(", ")}`, text.length);
  }

  received(stage: string, text: string): void {
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    const labels: string[] = [];
    if (frame.type === "Transition" && Array.isArray(frame.modifications)) {
      for (const change of frame.modifications) {
        if (!record(change) || typeof change.queryId !== "number") continue;
        const kind = this.queries.get(change.queryId) ?? "?";
        labels.push(`${String(change.type)} ${kind} ${Traffic.shape(change.value)}`.trim());
      }
      if (labels.length === 0) labels.push("transition");
      if (this.owed > 0) {
        this.settled += this.owed;
        this.owed = 0;
        this.settle();
      }
    } else if (frame.type === "MutationResponse" && typeof frame.requestId === "number") {
      const kind = this.mutations.get(frame.requestId) ?? "?";
      if (kind.endsWith(" ack")) this.owed += Traffic.acknowledged(frame.result);
      labels.push(`response ${kind} ${Traffic.shape(frame.result)}`.trim());
    } else labels.push(String(frame.type));
    this.count(`${stage} < ${labels.join(", ")}`, text.length);
  }

  private count(label: string, bytes: number): void {
    if (!label.startsWith("setup ")) this.sequence.push(`${label} (${bytes} B)`);
    const held = this.frames.get(label) ?? { frames: 0, bytes: 0 };
    held.frames += 1;
    held.bytes += bytes;
    this.frames.set(label, held);
  }

  private static kind(path: unknown, args: unknown): string {
    const first: unknown = Array.isArray(args) ? args[0] : undefined;
    const request = record(first) && record(first.request) ? first.request : first;
    const kind = record(request) && typeof request.kind === "string" ? request.kind : "";
    return `${String(path)}${kind === "" ? "" : ` ${kind}`}`;
  }

  /** The pages an ack applied ({@link Ack}). */
  private static acknowledged(result: unknown): number {
    return record(result) && typeof result.acknowledged === "number" ? result.acknowledged : 0;
  }

  /** What an answer carries: a watch's base, bodies, removals and part, a hold's closed pages. */
  private static shape(value: unknown): string {
    if (!record(value)) return "";
    if (value.split === true) return "split";
    if (value.closed === true) return "closed";
    if (value.kind === "era") return "era";
    if (Array.isArray(value.held)) {
      const closed = value.held.filter((slot) => record(slot) && slot.closed === true).length;
      return `held ${value.held.length - closed} closed ${closed}`;
    }
    if (Array.isArray(value.changes)) {
      const puts = value.changes.filter((change) => record(change) && change.op === "put").length;
      const removed = Array.isArray(value.removed) ? value.removed.length : 0;
      const part = typeof value.resultHash === "string" ? " part" : "";
      return `base ${String(value.base)} puts ${puts} removed ${removed}${part}`;
    }
    if (Array.isArray(value.pages)) return `pages ${value.pages.length}`;
    if (Array.isArray(value.pageIds)) return `inbox ${value.pageIds.length}`;
    return "";
  }
}
