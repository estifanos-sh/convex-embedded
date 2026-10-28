import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { convexToJson, type Value } from "convex/values";

import { SignIn } from "../../../demos/notes/lib/signin";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { Hex } from "../src/lib/digest";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Rows, Span } from "../../../docs/spec/sync/pages.yaml";

const pull = makeFunctionReference<"query">("embedded:pull");
const seedWatch = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const seedNests = makeFunctionReference<"mutation">("nests:seed");
const mark = makeFunctionReference<"mutation">("nests:mark");

const BODY = 200;
/** Rows past the page, so its first run is not done and pins its end at a cursor. */
const PAST = 20;
/** How long the outside write's runs, if any, are given to complete before the next phase. */
const QUIET_MS = 2000;
/** The staggered opens' cohorts, a head insert between each two. */
const COHORTS = 10;

type Answer = {
  kind?: "epoch";
  epoch?: number;
  fingerprints?: ArrayBuffer;
  resultHash?: string;
  continueCursor?: string | null;
  order?: "asc" | "desc";
  lo?: ArrayBuffer;
  hi?: ArrayBuffer;
  edge?: ArrayBuffer | null;
  built?: string[];
  changes?: unknown[];
  split?: true;
  refused?: string;
};

/** One device holding the page through its span and rows, as a plain Convex client. */
class Holder {
  readonly client: ConvexClient;
  /** The pinned span it subscribes. */
  request: Record<string, Value> | undefined;
  held = new Set<string>();
  prints = "";
  result: string | undefined;
  latest: Answer | undefined;
  spanBytes = 0;
  rowsBytes = 0;
  readonly #waiters = new Set<() => void>();

  constructor(url: string, token: string | undefined) {
    this.client = new ConvexClient(url);
    if (token !== undefined) this.client.setAuth(async () => token);
  }

  get key(): string {
    return JSON.stringify(convexToJson(this.request ?? null));
  }

  /** Whether its span answered members it does not hold. */
  get stale(): boolean {
    const prints = this.latest?.fingerprints;
    return prints !== undefined && Hex.encode(prints) !== this.prints;
  }

  async open(base: Record<string, Value>, count: number): Promise<void> {
    let epoch = 0;
    let first: Answer;
    for (;;) {
      first = (await this.client.query(pull, {
        request: { kind: "span", ...base, epoch, endCursor: null, rows: count },
      })) as Answer;
      if (first.kind !== "epoch") break;
      epoch = first.epoch ?? 0;
    }
    if (first.fingerprints === undefined || typeof first.continueCursor !== "string")
      throw new Error(`the span's open answered ${JSON.stringify(convexToJson(first as Value))}`);
    this.request = {
      kind: "span",
      ...base,
      epoch,
      endCursor: first.continueCursor,
      ...(first.order === undefined ? {} : { order: first.order }),
      ...(first.lo === undefined ? {} : { lo: first.lo }),
      ...(first.hi === undefined ? {} : { hi: first.hi }),
      ...(first.edge === undefined ? {} : { edge: first.edge }),
      built: first.built ?? [],
    };
    this.client.onUpdate(pull, { request: this.request }, (answer: Answer) => {
      this.spanBytes += Holder.size(answer);
      this.latest = answer;
      for (const waiter of this.#waiters) waiter();
    });
    await this.until(() => this.stale);
    await this.fetch();
  }

  /** Resolves once `ready` holds, checked at each answer. */
  until(ready: () => boolean): Promise<void> {
    return new Promise((resolve) => {
      const check = () => {
        if (!ready()) return;
        this.#waiters.delete(check);
        resolve();
      };
      this.#waiters.add(check);
      check();
    });
  }

  /**
   * Holds `rows` asking every member of its latest span it does not hold, and lands an answer
   * that carries each: one asking another set is asked again for what it lacks.
   */
  async fetch(): Promise<void> {
    for (;;) {
      const prints = Holder.split(this.latest?.fingerprints);
      const asked = prints.filter((print) => !this.held.has(print));
      const answer = await new Promise<Answer>((resolve) => {
        let answered = false;
        const stop = this.client.onUpdate(
          pull,
          {
            request: {
              ...this.request,
              kind: "rows",
              asked: Holder.pack(asked),
              ...(this.result === undefined ? {} : { result: this.result }),
            },
          },
          (rows: Answer) => {
            if (answered) return;
            answered = true;
            this.rowsBytes += Holder.size(rows);
            // A first answer from the client's cache comes before `onUpdate` returns `stop`.
            queueMicrotask(() => stop());
            resolve(rows);
          },
        );
      });
      const answered = Holder.split(answer.fingerprints);
      const lacking = answered.filter((print) => !this.held.has(print) && !asked.includes(print));
      const carried = answered.filter((print) => asked.includes(print)).length;
      if (lacking.length === 0 && carried === (answer.changes?.length ?? 0)) {
        this.held = new Set(answered);
        this.prints = Hex.encode(answer.fingerprints ?? new ArrayBuffer(0));
        this.result = answer.resultHash;
        return;
      }
    }
  }

  async close(): Promise<void> {
    await this.client.close();
  }

  static split(packed: ArrayBuffer | undefined): string[] {
    const bytes = new Uint8Array(packed ?? new ArrayBuffer(0));
    const out: string[] = [];
    for (let at = 0; at < bytes.length; at += 8) out.push(Hex.encode(bytes.subarray(at, at + 8)));
    return out;
  }

  static pack(prints: readonly string[]): ArrayBuffer {
    const out = new Uint8Array(prints.length * 8);
    prints.forEach((print, index) => {
      for (let at = 0; at < 8; at += 1)
        out[index * 8 + at] = Number.parseInt(print.slice(at * 2, at * 2 + 2), 16);
    });
    return out.buffer;
  }

  /** An answer's bytes as Convex's sync protocol carries it: its JSON encoding. */
  static size(answer: Answer): number {
    return JSON.stringify(convexToJson(answer as Value)).length;
  }
}

/**
 * The `span` workloads ({@link Span}, {@link Rows}): `scale` devices hold the first page of one
 * paginated query through `embedded:pull` `span` and `rows`, each a plain `ConvexClient`
 * subscription, and the deployment writes one row inside the page twice and one outside every
 * page. The report names each write's windows, its span runs up to every device seeing the change
 * and its rows runs up to every device landing it, so the backend venue's function log counts
 * the deployment's runs and cache answers per write. Variants, by name:
 * `span[-fields][-iI][-pP][-staggered]`, a page of a collaborative-field table (`nests`) rather
 * than a plain one (`watch`), the devices signed in as `I` identities round robin (anonymous when
 * unnamed), `P` rows a page (100), and the devices opening in cohorts with a head insert between
 * each two.
 */
export class SpanCheck {
  constructor(
    private readonly setting: Setting,
    private readonly workload: string,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, guardMs } = this.setting;
    const shape = /^span(-fields)?(?:-i([1-9]\d*))?(?:-p([1-9]\d*))?(-staggered)?$/.exec(
      this.workload,
    );
    if (shape === null) throw new Error(`${this.workload} is no span workload`);
    const fields = shape[1] !== undefined;
    const identities = shape[2] === undefined ? 0 : Number(shape[2]);
    const rows = shape[3] === undefined ? 100 : Number(shape[3]);
    const staggered = shape[4] !== undefined;
    const verdict = new Verdict(out, scale, this.workload);
    const guard = setTimeout(
      () => verdict.fail(`${this.workload} stalled past its guard`),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const seed = async (target: string, from: number, count: number) =>
      fields
        ? await hosted.mutation(seedNests, { run: target, from, count, body: "x" })
        : await hosted.mutation(seedWatch, { run: target, from, count, bytes: BODY });
    const change = async (target: string, n: number, body: string) =>
      fields
        ? await hosted.mutation(mark, { run: target, n, spent: body })
        : await hosted.mutation(bump, { run: target, n, body });
    await seed(run, 0, rows + PAST);
    await seed(`${run}:out`, 0, 1);
    const tokens = await Promise.all(
      Array.from({ length: identities }, (_, index) =>
        new SignIn(`span-${run}-${index}`).token(performance.timeOrigin + performance.now()),
      ),
    );
    const holders = Array.from(
      { length: scale },
      (_, k) => new Holder(url, identities === 0 ? undefined : tokens[k % identities]),
    );
    const base: Record<string, Value> = {
      runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
      query: fields ? "nests:paged" : "watch:paged",
      args: { run, paginationOpts: { numItems: rows, cursor: null } },
      cursor: null,
    };
    const now = () => Date.now() / 1000;
    const opened = now();
    if (staggered) {
      const cohort = Math.ceil(scale / COHORTS);
      for (let at = 0; at < scale; at += cohort) {
        await Promise.all(holders.slice(at, at + cohort).map((holder) => holder.open(base, rows)));
        if (at + cohort < scale) await seed(run, -1 - at / cohort, 1);
      }
    } else await Promise.all(holders.map((holder) => holder.open(base, rows)));
    const held = now();
    const keys = new Set(holders.map((holder) => holder.key)).size;
    const groups = new Set(
      holders.map((holder, k) => `${holder.key}:${identities === 0 ? 0 : k % identities}`),
    ).size;

    const write = async (n: number, body: string, target: string) => {
      for (const holder of holders) {
        holder.spanBytes = 0;
        holder.rowsBytes = 0;
      }
      const first = now();
      const started = performance.now();
      await change(target, n, body);
      const committed = performance.now() - started;
      if (target !== run) {
        await new Promise((resolve) => setTimeout(resolve, QUIET_MS));
        return { first, spanned: now(), last: now(), committedMs: Math.round(committed) };
      }
      await Promise.all(holders.map((holder) => holder.until(() => holder.stale)));
      const spanned = now();
      const seen = performance.now() - started;
      await Promise.all(holders.map((holder) => holder.fetch()));
      const shown = performance.now() - started;
      const per = (bytes: (holder: Holder) => number) =>
        Math.round(holders.reduce((sum, holder) => sum + bytes(holder), 0) / scale);
      return {
        first,
        spanned,
        last: now(),
        committedMs: Math.round(committed),
        spannedMs: Math.round(seen),
        shownMs: Math.round(shown),
        spanBytes: per((holder) => holder.spanBytes),
        rowsBytes: per((holder) => holder.rowsBytes),
      };
    };
    const phases = {
      open: { first: opened, last: held },
      inside: await write(rows / 2, `inside:`.padEnd(BODY, "y"), run),
      outside: await write(0, `outside:`.padEnd(BODY, "z"), `${run}:out`),
      again: await write(rows / 2 + 1, `again:`.padEnd(BODY, "w"), run),
    };
    await Promise.all(holders.map((holder) => holder.close()));
    clearTimeout(guard);
    const report = {
      browser: "node",
      rows: [],
      timed: [phases.inside.first, phases.again.last],
      devices: scale,
      pageRows: rows,
      fields,
      identities,
      staggered,
      keys,
      groups,
      phases,
      check: { pass: true, failures: [] },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.${this.workload}.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(
      `${this.workload} ${scale}: keys ${keys} groups ${groups} ${JSON.stringify(phases)}`,
    );
  }
}
