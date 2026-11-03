import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Wire } from "./linear/wire";
import { record } from "./runner/json.ts";
import type { Setting } from "./search";
import type { Cost, Watch } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const paged = makeFunctionReference<"query">("watch:paged");
const windowed = makeFunctionReference<"query">("watch:window");

const PAGE = 64;
const BODY = 40;
const SEED = 500;
const PAGES = [100, 1000] as const;
const SHAPES = ["paged", "together"] as const;

type Shape = (typeof SHAPES)[number];
type Item = { n: number; body: string };
type Page = { page: Item[]; isDone: boolean; continueCursor: string };

/** A device's frames: the page subscriptions they add, and the answers a change waits on ({@link Cost}). */
export class Frames {
  readonly kinds: Record<string, number> = {};
  private readonly asking = new Set<number>();
  private readonly mutating = new Set<number>();
  private readonly holds = new Set<number>();
  private readonly fetches = new Set<number>();
  private landed = 0n;
  private answered = 0n;
  mutations = 0;
  private reached = 0n;
  private waiting: { reached: () => boolean; resolve: () => void }[] = [];

  sent(text: string): void {
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    if (frame.type === "Mutation") {
      this.mutating.add(Number(frame.requestId));
      this.mutations += 1;
      this.check();
      const [arg] = Array.isArray(frame.args) ? frame.args : [];
      const kind = record(arg) && record(arg.request) ? arg.request.kind : undefined;
      if (kind === "hold") this.holds.add(Number(frame.requestId));
      return;
    }
    if (frame.type !== "ModifyQuerySet") return;
    for (const modification of Array.isArray(frame.modifications) ? frame.modifications : []) {
      if (!record(modification)) continue;
      if (modification.type === "Remove") this.asking.delete(Number(modification.queryId));
      if (modification.type !== "Add") continue;
      this.asking.add(Number(modification.queryId));
      const [arg] = Array.isArray(modification.args) ? modification.args : [];
      const request = record(arg) && record(arg.request) ? arg.request : {};
      const kind = typeof request.kind === "string" ? request.kind : "other";
      this.kinds[kind] = (this.kinds[kind] ?? 0) + 1;
      if (kind === "rows") this.fetches.add(Number(modification.queryId));
    }
  }

  received(text: string): void {
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    if (frame.type === "MutationResponse") {
      const id = Number(frame.requestId);
      this.mutating.delete(id);
      const ts = Frames.ts(frame.ts);
      if (ts !== undefined && ts > this.answered) this.answered = ts;
      if (this.holds.delete(id)) this.landed = ts ?? this.landed;
    } else if (frame.type === "Transition" && record(frame.endVersion)) {
      this.reached = Frames.ts(frame.endVersion.ts) ?? this.reached;
      for (const modification of Array.isArray(frame.modifications) ? frame.modifications : []) {
        if (!record(modification)) continue;
        const id = Number(modification.queryId);
        this.asking.delete(id);
        if (modification.type !== "QueryRemoved" && this.fetches.delete(id))
          this.landed = this.reached;
      }
    }
    this.check();
  }

  private check(): void {
    this.waiting = this.waiting.filter((waiter) => {
      if (!waiter.reached()) return true;
      waiter.resolve();
      return false;
    });
  }

  quiet(): Promise<true> {
    return this.until(() => this.asking.size === 0 && this.mutating.size === 0);
  }

  settled(): Promise<true> {
    return this.until(() => this.landed > 0n && this.reached >= this.landed);
  }

  /** Past `sent` mutations, each answered and a transition reached past the last. */
  caught(sent: number): Promise<true> {
    return this.until(
      () => this.mutations > sent && this.mutating.size === 0 && this.reached >= this.answered,
    );
  }

  take(): Record<string, number> {
    const taken = { ...this.kinds };
    for (const key of Object.keys(this.kinds)) delete this.kinds[key];
    this.landed = 0n;
    return taken;
  }

  private until(reached: () => boolean): Promise<true> {
    if (reached()) return Promise.resolve(true);
    return new Promise((resolve) => {
      this.waiting.push({ reached, resolve: () => resolve(true) });
    });
  }

  private static ts(value: unknown): bigint | undefined {
    if (typeof value !== "string") return undefined;
    const bytes = Buffer.from(value, "base64");
    return bytes.length === 8 ? bytes.readBigUInt64LE(0) : undefined;
  }
}

/** The `touched` check ({@link Watch}, {@link Cost}); `bench/SPEC.md` names what it counts. */
export class TouchedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`touched: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const landed = await Promise.race([waited, late]);
      clearTimeout(timer);
      if (landed === undefined) failures.push(`${stage}: ${what} within ${settleMs} ms`);
      return landed;
    };
    const changes: {
      shape: Shape;
      by: string;
      subject: string;
      pages: number;
      from: number;
      to: number;
      received: number;
      sent: number;
      added: Record<string, number>;
    }[] = [];
    const windows: Record<string, [number, number]> = {};
    /** The backend logs a run after its client heard it: a change's span ends at its client's next phase. */
    const closed = (subject: string) => {
      const last = changes.findLast((change) => change.subject === subject);
      if (last === undefined) return;
      last.to = Date.now() / 1000;
      windows[`${last.pages} ${last.shape} ${subject} change`] = [last.from, last.to];
    };
    let edits = 0;
    for (const pages of PAGES) {
      const list = `${run}:${pages}`;
      stage = `seed ${pages}`;
      for (let from = 0; from < pages * PAGE; from += SEED) {
        const args = { run: list, count: Math.min(SEED, pages * PAGE - from), bytes: BODY, from };
        while (
          await hosted.mutation(seed, args).then(
            () => false,
            (error: unknown) => {
              if (String(error).includes("TooManyWrites")) return true;
              throw error;
            },
          )
        )
          await new Promise((resolve) => setTimeout(resolve, 1000));
      }
      const middle = (pages / 2) * PAGE + PAGE / 2;
      const shows = (body: string) => (items: Item[]) =>
        items.some((row) => row.n === middle && row.body === body);
      const page = (k: number): Record<string, Value> => ({
        run: list,
        lo: k * PAGE,
        hi: (k + 1) * PAGE,
      });
      for (const shape of SHAPES) {
        stage = `${shape} embedded ${pages}`;
        const wire = new Wire();
        const frames = new Frames();
        const device = new Replica(join(stores, `touched-${run}`, `${shape}-${pages}.db`), url, {
          taps: {
            sent: (text) => {
              wire.taps.sent(text);
              frames.sent(text);
            },
            received: (text) => {
              wire.taps.received(text);
              frames.received(text);
            },
          },
        });
        closed("embedded");
        await device.open(true);
        await bounded(
          "the device to read idle",
          device.idle().then(() => true),
        );
        let touched: { reference: typeof paged; args: Record<string, Value> } | undefined;
        if (shape === "paged") {
          let cursor: string | null = null;
          for (let k = 0; k < pages; k += 1) {
            const args: Record<string, Value> = {
              run: list,
              paginationOpts: { numItems: PAGE, cursor },
            };
            device.watch(paged, args, () => {});
            if (k === pages / 2) touched = { reference: paged, args };
            const answer: Page | undefined = await bounded(
              `page ${k}`,
              device.until<Page>(paged, args, (held) => held.page.length > 0 || held.isDone),
            );
            if (answer === undefined || answer.isDone) break;
            cursor = answer.continueCursor;
          }
        } else {
          for (let k = 0; k < pages; k += 1) device.watch(windowed, page(k), () => {});
          await bounded(
            "every query to answer",
            Promise.all(
              Array.from({ length: pages }, (_, k) =>
                device.until<Item[]>(windowed, page(k), (items) => items.length === PAGE),
              ),
            ),
          );
          touched = { reference: windowed, args: page(pages / 2) };
        }
        await bounded(
          "the device to read idle once it holds every page",
          device.idle().then(() => true),
        );
        await bounded("every page request to answer", frames.quiet());
        if (touched === undefined) failures.push(`${stage}: the device held no middle page`);
        else {
          const body = `embedded ${(edits += 1)}`;
          wire.clear();
          frames.take();
          const settled = frames.settled();
          const from = Date.now() / 1000;
          await hosted.mutation(bump, { run: list, n: middle, body });
          const edited = shows(body);
          await bounded(
            "the page to show the edit",
            device.until<Page | Item[]>(touched.reference, touched.args, (held) =>
              edited(Array.isArray(held) ? held : held.page),
            ),
          );
          await bounded("the page's rows fetch or hold to land", settled);
          changes.push({
            shape,
            subject: "embedded",
            by: "watch:bump",
            pages,
            from,
            to: from,
            received: wire.received,
            sent: wire.sent,
            added: frames.take(),
          });
        }
        await device.destroy();

        stage = `${shape} plain ${pages}`;
        const plainWire = new Wire();
        closed("plain");
        const plain = new ConvexClient(url, { webSocketConstructor: plainWire.socket(() => {}) });
        const heard: ((items: Item[]) => void)[] = [];
        const firsts: Promise<Item[] | Page>[] = [];
        const listen = (k: number, reference: typeof paged, args: Record<string, Value>) => {
          let first: (answer: Item[] | Page) => void = () => {};
          firsts[k] = new Promise((resolve) => {
            first = resolve;
          });
          plain.onUpdate(reference, args, (answer: Item[] | Page) => {
            first(answer);
            heard[k]?.(Array.isArray(answer) ? answer : answer.page);
          });
        };
        let held = 0;
        if (shape === "paged") {
          let cursor: string | null = null;
          for (let k = 0; k < pages; k += 1) {
            listen(k, paged, { run: list, paginationOpts: { numItems: PAGE, cursor } });
            const answer = await bounded(
              `plain page ${k}`,
              firsts[k] ?? Promise.resolve(undefined),
            );
            if (answer === undefined || Array.isArray(answer)) break;
            held += 1;
            if (answer.isDone) break;
            cursor = answer.continueCursor;
          }
        } else {
          for (let k = 0; k < pages; k += 1) listen(k, windowed, page(k));
          held = (await bounded("every plain query to answer", Promise.all(firsts)))?.length ?? 0;
        }
        if (held !== pages) failures.push(`${stage}: plain Convex held ${held} of ${pages} pages`);
        else {
          const body = `plain ${(edits += 1)}`;
          plainWire.clear();
          const from = Date.now() / 1000;
          const edited = shows(body);
          const shown = new Promise<true>((resolve) => {
            heard[pages / 2] = (items) => {
              if (edited(items)) resolve(true);
            };
          });
          await hosted.mutation(bump, { run: list, n: middle, body });
          await bounded("plain Convex to show the edit", shown);
          changes.push({
            shape,
            subject: "plain",
            by: "watch:bump",
            pages,
            from,
            to: from,
            received: plainWire.received,
            sent: plainWire.sent,
            added: {},
          });
        }
        await plain.close();
      }
    }
    closed("embedded");
    closed("plain");
    clearTimeout(guard);
    const gates = SHAPES.flatMap((shape) => {
      const of = (subject: string, pages: number) =>
        changes.find(
          (change) =>
            change.shape === shape && change.subject === subject && change.pages === pages,
        );
      const [n, m] = PAGES;
      const small = of("embedded", n);
      const large = of("embedded", m);
      const subscriptions = (change: typeof small) =>
        Object.values(change?.added ?? {}).reduce((sum, count) => sum + count, 0);
      const bytes = {
        gate: `touched ${shape}: bytes the device receives for one change, over pages held`,
        unit: "bytes per change",
        n,
        m,
        at: small?.received,
        atM: large?.received,
        plain: of("plain", n)?.received,
        plainM: of("plain", m)?.received,
        bound: "<= 1.5x",
        pass: small !== undefined && large !== undefined && large.received <= 1.5 * small.received,
      };
      const added = {
        gate: `touched ${shape}: page subscriptions the device adds for one change, over pages held`,
        unit: "subscriptions per change",
        n,
        m,
        at: subscriptions(small),
        atM: subscriptions(large),
        bound: "at M <= at N",
        pass:
          small !== undefined &&
          large !== undefined &&
          subscriptions(large) <= subscriptions(small),
      };
      if (!bytes.pass)
        failures.push(
          `${shape}: one change sent the device ${large?.received} bytes holding ${m} pages against ${small?.received} holding ${n}`,
        );
      if (!added.pass)
        failures.push(
          `${shape}: one change added ${added.atM} page subscriptions holding ${m} pages against ${added.at} holding ${n}`,
        );
      return [bytes, added];
    });
    for (const failure of failures) console.error(`touched: ${failure}`);
    for (const gate of gates) console.log(`gate ${JSON.stringify(gate)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "touched",
      phase: "once",
      ops: changes.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const result = {
      browser: "node",
      rows: [row],
      scale,
      changes,
      windows,
      gates,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.touched.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(result, null, 2));
    }
    console.log(JSON.stringify(changes));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
