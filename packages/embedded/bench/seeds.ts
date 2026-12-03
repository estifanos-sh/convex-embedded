import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";
import { DocumentSize } from "../src/lib/size";
import { Lineage } from "../src/component/sequenced/lineage";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Behind, Idle, Listed, Wedged } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("kinds:seed");
const grow = makeFunctionReference<"mutation">("kinds:grow");
const get = makeFunctionReference<"query">("kinds:get");
const control = makeFunctionReference<"query">("sequencer:control");
const partsSeed = makeFunctionReference<"mutation">("parts:seed");
const rewrite = makeFunctionReference<"mutation">("parts:rewrite");
const partsGet = makeFunctionReference<"query">("parts:get");

const HOSTED = 200;
const LAST = 16;
const REWRITES = 4;
const PINNED = 10;
const ITEMS = { count: 12, width: 8000 };
const LINEAR = 1.5;
const SETTLE = "_embedded/transport/_settle:run";

interface Spent {
  readonly calls: number;
  readonly documents: number;
  readonly bytes: number;
  readonly ms: number;
}

/**
 * `bench/SPEC.md`, `seeds`: {@link Listed}, {@link Wedged}. A hosted append reads every chunk of
 * the list it writes whole ({@link Behind}), so its documents are judged by the bytes of that list.
 */
export class SeedsCheck {
  readonly #failures: string[] = [];
  readonly #client: ConvexClient;
  readonly #hosted: ConvexHttpClient;
  readonly #marks: Marks;
  #named = "open";
  #shown = "";
  #verdict: Verdict | undefined;
  #guard: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly setting: Setting) {
    this.#client = new ConvexClient(setting.url);
    this.#hosted = new ConvexHttpClient(setting.url);
    if (setting.out === undefined)
      throw new TypeError("the seeds check reads the function log beside its report");
    this.#marks = new Marks(`${setting.out}.backend.functions.jsonl`);
  }

  get #stage(): string {
    return this.#named;
  }

  /**
   * The wait the check stands at. The guard counts from the last one named, so it fires on a wait
   * that never ended, never on a check whose many waits each ended in turn.
   */
  set #stage(stage: string) {
    this.#named = stage;
    this.#shown = "";
    this.#arm();
  }

  #arm(): void {
    const verdict = this.#verdict;
    if (verdict === undefined) return;
    clearTimeout(this.#guard);
    this.#guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${this.#named}${this.#shown}`),
      this.setting.guardMs,
    );
  }

  /**
   * {@link Wedged}: the failure the field's control holds, if any. The control names no idle
   * field ({@link Idle}: a fold that finds nothing leaves its job named), so a wait ends on the
   * row the fold renders and the control is read once after it.
   */
  async #failure(field: string): Promise<string | undefined> {
    const held = record(await this.#client.query(control, { field }));
    return typeof held?.failure === "string" ? held.failure : undefined;
  }

  /** The run's list once it shows `count` items: its bytes. */
  async #listed(run: string, count: number): Promise<number> {
    return await new Promise<number>((shown) => {
      const stop = this.#client.onUpdate(get, { run }, (row) => {
        const list = record(record(row)?.nested)?.list;
        if (!Array.isArray(list) || list.length !== count) return;
        stop();
        shown(DocumentSize.value(list));
      });
    });
  }

  /** The run's row shows rewrite `rewrite`; the stage names what it showed last while it waits. */
  async #shows(run: string, rewrite: number): Promise<void> {
    this.#stage = `${this.#stage}: the deployment's row shows rewrite ${String(rewrite)}`;
    this.#shown = "; no answer yet";
    await new Promise<void>((shown) => {
      const stop = this.#client.onUpdate(partsGet, { run }, (held) => {
        const items = record(record(held)?.doc)?.items;
        const first = Array.isArray(items) ? record(items[0])?.n : undefined;
        const at = Array.isArray(first) ? first[0] : undefined;
        this.#shown = `; it shows ${Array.isArray(items) ? items.length : "no"} items, the first from ${String(at)}`;
        if (at !== rewrite) return;
        stop();
        shown();
      });
    });
  }

  async #spent(name: string, since: number, until = Infinity): Promise<Spent> {
    await this.#marks.fence(this.#hosted);
    const out = { calls: 0, documents: 0, bytes: 0, ms: 0 };
    for (const event of this.#marks.lines()) {
      const at = Number(event.timestamp);
      if (at < since || at >= until || event.identifier !== name) continue;
      const usage = record(event.usageStats) ?? {};
      out.calls += 1;
      out.documents += Number(usage.databaseReadDocuments ?? 0);
      out.bytes += Number(usage.databaseReadBytes ?? 0);
      out.ms += Number(event.executionTime ?? 0) * 1000;
    }
    return out;
  }

  async #settles(since: number): Promise<{ runs: number; most: number; died: string[] }> {
    await this.#marks.fence(this.#hosted);
    let [runs, most] = [0, 0];
    const died: string[] = [];
    for (const event of this.#marks.lines(since)) {
      if (event.identifier !== SETTLE) continue;
      runs += 1;
      most = Math.max(most, Number(record(event.usageStats)?.databaseReadBytes ?? 0));
      if (typeof event.error === "string") died.push(event.error.slice(0, 160));
    }
    return { runs, most, died };
  }

  async #mixed(tag: string, path: string): Promise<Spent & { hosted: Spent }> {
    this.#stage = `${tag}: a device beside hosted writes`;
    const device = new Replica(path, this.setting.url);
    await device.open(true);
    await device.hold(get, { run: tag }, Boolean);
    const since = await this.#marks.fence(this.#hosted);
    for (let at = 0; at < LAST; at += 1)
      await Promise.all([
        device.mutation(grow, { run: tag, count: 1 }),
        this.#hosted.mutation(grow, { run: tag, count: 1 }),
      ]);
    await device.idle();
    const until = await this.#marks.fence(this.#hosted);
    for (const settled of device.settled)
      if (!String(settled.outcome).startsWith("applied"))
        this.#failures.push(`${tag}: a device's append settled ${String(settled.outcome)}`);
    await device.destroy();
    const spent = await this.#spent("embedded:push", since, until);
    return { ...spent, hosted: await this.#spent("kinds:grow", since, until) };
  }

  async #hostedList(
    writes: number,
    run: string,
  ): Promise<Spent & { mixed: Spent; listed: number }> {
    const tag = `${run}:hosted:${writes}`;
    this.#stage = `${tag}: one device row`;
    await this.#hosted.mutation(seed, { run: tag });
    const device = new Replica(
      join(this.setting.stores, `seeds-${run}`, `${writes}.db`),
      this.setting.url,
    );
    await device.open(true);
    await device.hold(get, { run: tag }, Boolean);
    await device.mutation(grow, { run: tag, count: 1 });
    await device.idle();
    await this.#listed(tag, 1);
    await device.destroy();
    for (let at = 0; at < writes - LAST; at += 1) {
      this.#stage = `${tag}: hosted write ${String(at)} of ${String(writes)}`;
      await this.#hosted.mutation(grow, { run: tag, count: 1 });
    }
    const since = await this.#marks.fence(this.#hosted);
    for (let at = writes - LAST; at < writes; at += 1) {
      this.#stage = `${tag}: hosted write ${String(at)} of ${String(writes)}`;
      await this.#hosted.mutation(grow, { run: tag, count: 1 });
    }
    this.#stage = `${tag}: the list shows ${String(1 + writes)} items`;
    const until = await this.#marks.fence(this.#hosted);
    const listed = await this.#listed(tag, 1 + writes);
    const spent = await this.#spent("kinds:grow", since, until);
    const mixed = await this.#mixed(
      tag,
      join(this.setting.stores, `seeds-${run}`, `${writes}-mixed.db`),
    );
    await this.#listed(tag, 1 + writes + 2 * LAST);
    return { ...spent, mixed, listed };
  }

  async #pinned(run: string, writes: number): Promise<Record<string, unknown>> {
    const tag = `${run}:pinned:${writes}`;
    this.#stage = `${tag}: hold`;
    await this.#hosted.mutation(partsSeed, { run: tag });
    const row = record(await this.#hosted.query(partsGet, { run: tag }));
    const field = Lineage.ref("parts", String(row?._id), "doc");
    const silent = new Replica(
      join(this.setting.stores, `seeds-${run}`, `silent-${writes}.db`),
      this.setting.url,
    );
    const writer = new Replica(
      join(this.setting.stores, `seeds-${run}`, `pinned-${writes}.db`),
      this.setting.url,
    );
    await silent.open(true);
    await writer.open(true);
    await silent.hold(partsGet, { run: tag }, Boolean);
    await writer.hold(partsGet, { run: tag }, Boolean);
    await silent.mutation(rewrite, { run: tag, count: 1, width: 1, fill: 1 });
    await silent.idle();
    await this.#shows(tag, 1);
    await silent.online(false);
    const since = await this.#marks.fence(this.#hosted);
    for (let at = 0; at < writes; at += 1) {
      this.#stage = `${tag}: the writer's rewrite ${String(at)} of ${String(writes)} settles`;
      await writer.mutation(rewrite, { run: tag, ...ITEMS, fill: at });
      await writer.idle();
    }
    this.#stage = tag;
    await this.#shows(tag, writes - 1);
    const failure = await this.#failure(field);
    if (failure !== undefined) this.#failures.push(`${tag}: wedged ${failure}`);
    const outcomes: Record<string, number> = {};
    for (const settled of writer.settled) {
      const key = `${String(settled.outcome)} ${String(settled.code ?? "")}`;
      outcomes[key] = (outcomes[key] ?? 0) + 1;
    }
    for (const [outcome, count] of Object.entries(outcomes))
      if (!outcome.startsWith("applied")) this.#failures.push(`${tag}: ${count} ${outcome}`);
    const settles = await this.#settles(since);
    for (const died of settles.died) this.#failures.push(`${tag}: a settle died: ${died}`);
    this.#stage = `${tag}: the silent device returns`;
    await silent.mutation(rewrite, { run: tag, count: 1, width: 1, fill: 2 });
    const from = silent.settled.length;
    await silent.online(true);
    await silent.idle();
    const returned: Record<string, number> = {};
    for (const settled of silent.settled) {
      const key = `${String(settled.outcome)} ${String(settled.code ?? "")} ${String(settled.refusal ?? "")}`;
      returned[key] = (returned[key] ?? 0) + 1;
    }
    for (const [outcome, count] of Object.entries(returned))
      if (!outcome.startsWith("applied") && !outcome.includes("limitExceeded"))
        this.#failures.push(`${tag}: its return settled ${count} ${outcome}`);
    const kept = silent.settled
      .slice(from)
      .some((settled) => String(settled.outcome).startsWith("applied"));
    await this.#shows(tag, kept ? 2 : writes - 1);
    await writer.idle();
    this.#stage = `${tag}: both devices agree`;
    const doc = JSON.stringify(record(await writer.query(partsGet, { run: tag }))?.doc);
    await silent.hold(partsGet, { run: tag }, (seen) => JSON.stringify(record(seen)?.doc) === doc);
    await writer.destroy();
    await silent.destroy();
    return { writes, ...settles, outcomes, returned, failure };
  }

  async #rewritten(writes: number, run: string): Promise<Record<string, unknown>> {
    const tag = `${run}:rewrite:${writes}`;
    this.#stage = `${tag}: hold`;
    await this.#hosted.mutation(partsSeed, { run: tag });
    const row = record(await this.#hosted.query(partsGet, { run: tag }));
    const field = Lineage.ref("parts", String(row?._id), "doc");
    const writer = new Replica(
      join(this.setting.stores, `seeds-${run}`, `rewrite-${writes}.db`),
      this.setting.url,
    );
    await writer.open(true);
    await writer.hold(partsGet, { run: tag }, Boolean);
    const since = await this.#marks.fence(this.#hosted);
    for (let at = 0; at < writes; at += 1) {
      this.#stage = `${tag}: the writer's rewrite ${String(at)} of ${String(writes)} settles`;
      await writer.mutation(rewrite, { run: tag, ...ITEMS, fill: at });
      await writer.idle();
    }
    this.#stage = tag;
    // A refused rewrite never renders: its settlement ends the wait the row's answer would.
    if (writer.settled.every((settled) => String(settled.outcome) === "applied"))
      await this.#shows(tag, writes - 1);
    const wedged = await this.#failure(field);
    if (wedged !== undefined) this.#failures.push(`${tag}: wedged ${wedged}`);
    const outcomes: Record<string, number> = {};
    for (const settled of writer.settled) {
      const key = `${String(settled.outcome)} ${String(settled.code ?? "")}`;
      outcomes[key] = (outcomes[key] ?? 0) + 1;
    }
    for (const [outcome, count] of Object.entries(outcomes))
      if (!outcome.startsWith("applied")) this.#failures.push(`${tag}: ${count} ${outcome}`);
    await writer.destroy();
    const settles = await this.#settles(since);
    for (const died of settles.died) this.#failures.push(`${tag}: a settle died: ${died}`);
    return { writes, ...settles, outcomes };
  }

  async run(): Promise<void> {
    const { scale, out } = this.setting;
    const verdict = new Verdict(out, scale, "seeds");
    verdict.watch();
    this.#verdict = verdict;
    this.#arm();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = [
      await this.#hostedList(HOSTED, run),
      await this.#hostedList(10 * HOSTED, run),
    ] as const;
    const rewritten = [
      await this.#rewritten(REWRITES, run),
      await this.#rewritten(10 * REWRITES, run),
    ];
    const pinned = [await this.#pinned(run, PINNED), await this.#pinned(run, 10 * PINNED)];
    clearTimeout(this.#guard);
    await this.#client.close();
    const each = hosted.map(
      ({ documents, calls, listed }) => documents / Math.max(1, calls) / Math.max(1, listed),
    );
    const ratio = (each[1] ?? Infinity) / (each[0] ?? 1);
    console.log(`check seeds: hosted ${JSON.stringify(hosted)} ratio ${ratio.toFixed(2)}`);
    console.log(`check seeds: rewritten ${JSON.stringify(rewritten)}`);
    console.log(`check seeds: pinned ${JSON.stringify(pinned)}`);
    if (!(ratio <= LINEAR))
      this.#failures.push(
        `a hosted write reads ${ratio.toFixed(2)}x the documents a byte of its list at 10N`,
      );
    const most = rewritten.map((held) => Number(held.most));
    if (!((most[1] ?? Infinity) <= LINEAR * (most[0] ?? 0)))
      this.#failures.push(`a settle reads ${JSON.stringify(most)} bytes at N and 10N rewrites`);
    const lagged = pinned.map((held) => Number(held.most));
    if (!((lagged[1] ?? Infinity) <= LINEAR * (lagged[0] ?? 0)))
      this.#failures.push(`a settle past a silent device reads ${JSON.stringify(lagged)} bytes`);
    const racing = hosted.map(({ mixed }) => mixed.documents / Math.max(1, mixed.calls));
    const raced = (racing[1] ?? Infinity) / (racing[0] ?? 1);
    console.log(`check seeds: racing ${JSON.stringify(racing)} ratio ${raced.toFixed(2)}`);
    if (!(raced <= LINEAR))
      this.#failures.push(`a device racing hosted writes reads ${raced.toFixed(2)}x at 10N`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "seeds",
      ops: hosted.length + rewritten.length,
    };
    for (const failure of this.#failures) console.error(`check seeds: ${failure}`);
    const written = `${out}.backend.${scale}.seeds.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(
      written,
      JSON.stringify(
        {
          browser: "node",
          rows: [row],
          hosted,
          rewritten,
          pinned,
          ratio,
          check: { pass: this.#failures.length === 0, failures: this.#failures },
        },
        null,
        2,
      ),
    );
    process.exit(this.#failures.length === 0 ? 0 : 1);
  }
}
