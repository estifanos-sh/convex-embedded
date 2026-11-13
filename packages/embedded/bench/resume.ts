import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const whole = makeFunctionReference<"query">("notes:whole");
const list = makeFunctionReference<"query">("notes:list");
const plainSeed = makeFunctionReference<"mutation">("controls:seed");
const plainRevise = makeFunctionReference<"mutation">("controls:revise");
const plainPoint = makeFunctionReference<"query">("controls:point");

const NOTES = 20;
const EDITED = 4;
const FILL = 1024;
const gaps = (process.env.EMBEDDED_RESUME_GAPS ?? "").split(",").filter(Boolean).map(Number);
const gap = (cycle: number): number => gaps[cycle] ?? 3000;

interface Frame {
  at: number;
  way: "sent" | "received";
  type: string;
  bytes: number;
  said: Record<string, unknown>;
}

const record = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};
const items = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const word = (value: unknown): string => (typeof value === "string" ? value : "");

class Frames {
  readonly all: Frame[] = [];
  readonly #queries = new Map<unknown, string>();
  readonly #heard = new Set<() => void>();

  get taps(): { sent: (text: string) => void; received: (text: string) => void } {
    return {
      sent: (text) => this.note("sent", text),
      received: (text) => this.note("received", text),
    };
  }

  note(way: "sent" | "received", text: string): void {
    let message: Record<string, unknown> = {};
    try {
      message = record(JSON.parse(text));
    } catch {
      message = { type: "unparsed" };
    }
    const type = String(message.type);
    const said: Record<string, unknown> = {};
    if (type === "ModifyQuerySet") {
      const kinds: Record<string, number> = {};
      const added: unknown[] = [];
      for (const each of items(message.modifications)) {
        const change = record(each);
        const request = record(record(items(change.args)[0]).request);
        const kind =
          change.type === "Add"
            ? `${String(change.udfPath)}${request.kind === undefined ? "" : `:${word(request.kind)}`}`
            : String(change.type);
        kinds[kind] = (kinds[kind] ?? 0) + 1;
        if (change.type === "Add") {
          this.#queries.set(change.queryId, kind);
          added.push(change.queryId);
        }
      }
      Object.assign(said, { kinds, added, base: message.baseVersion, to: message.newVersion });
    } else if (type === "Mutation" || type === "Action") {
      const request = record(record(items(message.args)[0]).request);
      Object.assign(said, {
        request: message.requestId,
        path: message.udfPath,
        kind: request.kind,
        records: Array.isArray(request.records) ? request.records.length : undefined,
      });
    } else if (type === "Transition") {
      const kinds: Record<string, number> = {};
      const updated: unknown[] = [];
      for (const each of items(message.modifications)) {
        const change = record(each);
        const kind = `${String(change.type)} ${this.#queries.get(change.queryId) ?? "?"}`;
        kinds[kind] = (kinds[kind] ?? 0) + 1;
        updated.push(change.queryId);
      }
      Object.assign(said, {
        kinds,
        updated,
        from: record(message.startVersion).querySet,
        to: record(message.endVersion).querySet,
      });
    } else if (type === "MutationResponse" || type === "ActionResponse") {
      Object.assign(said, { request: message.requestId, success: message.success });
    } else if (type === "Connect") {
      Object.assign(said, { count: message.connectionCount, reason: message.lastCloseReason });
    }
    this.all.push({ at: performance.now(), way, type, bytes: Buffer.byteLength(text), said });
    if (type !== "Ping") for (const heard of this.#heard) heard();
  }

  since(from: number): Frame[] {
    return this.all.filter((frame) => frame.at >= from);
  }

  hear(heard: () => void): () => void {
    this.#heard.add(heard);
    return () => this.#heard.delete(heard);
  }

  until(reached: () => boolean): Promise<void> {
    const { promise, resolve } = Promise.withResolvers<void>();
    if (reached()) resolve();
    else {
      const stop = this.hear(() => {
        if (!reached()) return;
        stop();
        resolve();
      });
    }
    return promise;
  }

  /** Resolves once every query the first query set sent at or after `from` asked is answered. */
  held(from: number): Promise<void> {
    return this.until(() => current(this.since(from)) !== undefined);
  }
}

/** `waiting`, or `undefined` once `quietMs` pass with no frame but a ping in `heard`: a hang guard. */
const guarded = <T>(
  waiting: Promise<T>,
  heard: readonly Frames[],
  quietMs: number,
  stalled: () => void,
): Promise<T | undefined> => {
  const { promise, resolve, reject } = Promise.withResolvers<T | undefined>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const stops: (() => void)[] = [];
  const end = () => {
    clearTimeout(timer);
    for (const stop of stops) stop();
  };
  const arm = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      end();
      stalled();
      resolve(undefined);
    }, quietMs);
  };
  for (const frames of heard) stops.push(frames.hear(arm));
  arm();
  waiting.then(
    (value) => {
      end();
      resolve(value);
    },
    (error: unknown) => {
      end();
      reject(error);
    },
  );
  return promise;
};

class Gate {
  up = true;
  readonly frames = new Frames();
  readonly #live = new Set<WebSocket>();
  readonly #waiting: (() => void)[] = [];
  #dialed: (() => void) | undefined;

  get socket(): typeof WebSocket {
    const live = this.#live;
    const waiting = this.#waiting;
    const frames = this.frames;
    const up = () => this.up;
    const dialed = () => this.#dialed?.();
    class Gated {
      onopen: ((event: Event) => void) | null = null;
      onmessage: ((event: MessageEvent) => void) | null = null;
      onclose: ((event: CloseEvent) => void) | null = null;
      onerror: ((event: Event) => void) | null = null;
      #real: WebSocket | undefined;
      #closed = false;

      constructor(url: string | URL) {
        const dial = () => {
          if (this.#closed) return;
          const real = new WebSocket(url);
          this.#real = real;
          live.add(real);
          real.onopen = (event) => this.onopen?.(event);
          real.onmessage = (event) => {
            frames.note("received", String(event.data));
            this.onmessage?.(event);
          };
          real.onerror = (event) => this.onerror?.(event);
          real.onclose = (event) => {
            live.delete(real);
            this.onclose?.(event);
          };
        };
        if (up()) dial();
        else {
          waiting.push(dial);
          dialed();
        }
      }

      get readyState(): number {
        return this.#real?.readyState ?? 0;
      }

      get bufferedAmount(): number {
        return this.#real?.bufferedAmount ?? 0;
      }

      send(data: string): void {
        frames.note("sent", data);
        this.#real?.send(data);
      }

      close(code?: number, reason?: string): void {
        this.#closed = true;
        this.#real?.close(code, reason);
      }
    }
    return Gated as unknown as typeof WebSocket;
  }

  down(): Promise<void> {
    this.up = false;
    const asked = new Promise<void>((resolve) => {
      this.#dialed = resolve;
    });
    for (const socket of this.#live) socket.close();
    return asked;
  }

  rise(): void {
    this.up = true;
    for (const dial of this.#waiting.splice(0)) dial();
  }
}

interface Phases {
  writes: number;
  offlineWritesMs: number;
  connectSent: number | undefined;
  querySetSent: number | undefined;
  firstTransition: number | undefined;
  identityAnswered: number | undefined;
  firstWriteSent: number | undefined;
  firstWriteAnswered: number | undefined;
  lastWriteAnswered: number | undefined;
  queriesCurrent: number | undefined;
  watchesAnswered: number | undefined;
  secondFirst: number | undefined;
  secondHalf: number | undefined;
  secondAll: number | undefined;
  idle: number | undefined;
  calls: number;
  recordsPerCall: number[];
  sent: Record<string, { frames: number; bytes: number }>;
  received: Record<string, { frames: number; bytes: number }>;
  from: number;
  to: number;
  timeline: { at: number; way: string; type: string; bytes: number; said: unknown }[];
}

const tally = (frames: Frame[], way: "sent" | "received") => {
  const totals: Record<string, { frames: number; bytes: number }> = {};
  for (const frame of frames.filter((each) => each.way === way)) {
    const total = (totals[frame.type] ??= { frames: 0, bytes: 0 });
    total.frames += 1;
    total.bytes += frame.bytes;
  }
  return totals;
};

const current = (frames: Frame[]): Frame | undefined => {
  const first = frames.find((frame) => frame.way === "sent" && frame.type === "ModifyQuerySet");
  const asked = new Set(items(first?.said.added));
  for (const frame of frames) {
    if (frame.way !== "received" || frame.type !== "Transition") continue;
    for (const id of items(frame.said.updated)) asked.delete(id);
    if (asked.size === 0) return frame;
  }
  return undefined;
};

const phases = (
  frames: Frame[],
  from: number,
  push: (frame: Frame) => boolean,
  identity: string | undefined,
): Pick<
  Phases,
  | "connectSent"
  | "querySetSent"
  | "firstTransition"
  | "identityAnswered"
  | "firstWriteSent"
  | "firstWriteAnswered"
  | "lastWriteAnswered"
  | "queriesCurrent"
  | "calls"
  | "recordsPerCall"
  | "sent"
  | "received"
  | "timeline"
> => {
  const ms = (frame: Frame | undefined) => (frame === undefined ? undefined : frame.at - from);
  const sent = frames.filter((frame) => frame.way === "sent");
  const received = frames.filter((frame) => frame.way === "received");
  const pushes = sent.filter(push);
  const requests = new Set(pushes.map((frame) => frame.said.request));
  const answers = received.filter(
    (frame) => frame.type === "MutationResponse" && requests.has(frame.said.request),
  );
  return {
    connectSent: ms(sent.find((frame) => frame.type === "Connect")),
    querySetSent: ms(sent.find((frame) => frame.type === "ModifyQuerySet")),
    firstTransition: ms(received.find((frame) => frame.type === "Transition")),
    identityAnswered:
      identity === undefined
        ? undefined
        : ms(
            received.find(
              (frame) =>
                frame.type === "Transition" &&
                Object.keys(record(frame.said.kinds)).some((kind) => kind.endsWith(identity)),
            ),
          ),
    firstWriteSent: ms(pushes[0]),
    firstWriteAnswered: ms(answers[0]),
    lastWriteAnswered: ms(answers.at(-1)),
    queriesCurrent: ms(current(frames)),
    calls: pushes.length,
    recordsPerCall: pushes.map((frame) => Number(frame.said.records ?? 1)),
    sent: tally(frames, "sent"),
    received: tally(frames, "received"),
    timeline: frames
      .filter((frame) => frame.type !== "Ping")
      .slice(0, 400)
      .map(({ at, way, type, bytes, said }) => ({
        at: Math.round((at - from) * 10) / 10,
        way,
        type,
        bytes,
        said: { ...said, added: undefined, updated: items(said.updated).length || undefined },
      })),
  };
};

/**
 * The `resume` measurement: a device holding the notes demo's shape (a list and {@link NOTES}
 * notes, {@link EDITED} of them written before) goes offline, writes `writes` keystrokes, and
 * comes back, a second device watching; each phase is timed from the network coming up, off the
 * returning device's frames, beside a Convex client doing the same on the plain deployment.
 */
export class ResumeCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, plain, settleMs } = this.setting;
    const verdict = new Verdict(out, scale, "resume");
    let stage = "start";
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      this.setting.guardMs,
    );
    const started = performance.now();
    const sizes = (process.env.EMBEDDED_RESUME_WRITES ?? "0,200,1000").split(",").map(Number);
    const reopens = (process.env.EMBEDDED_RESUME_REOPENS ?? "0,200,1000").split(",").map(Number);
    const cases: Record<string, Phases> = {};
    const failures: string[] = [];
    const cycles = Number(process.env.EMBEDDED_RESUME_CYCLES ?? 0);
    if (cycles > 0) {
      stage = "cycles";
      Object.assign(cases, await this.cycles(url, cycles, settleMs, failures));
      if (plain !== undefined)
        Object.assign(cases, await this.plainCycles(plain, cycles, settleMs, failures));
      for (const [name, read] of Object.entries(cases))
        console.info(`resume ${name}: ${JSON.stringify({ ...read, timeline: undefined })}`);
    }
    for (const writes of sizes) {
      stage = `ours ${writes}`;
      cases[`ours-${writes}`] = await this.ours(url, writes, settleMs, failures, false);
      console.info(
        `resume ours-${writes}: ${JSON.stringify({ ...cases[`ours-${writes}`], timeline: undefined })}`,
      );
      if (reopens.includes(writes)) {
        stage = `reopened ${writes}`;
        cases[`reopened-${writes}`] = await this.ours(url, writes, settleMs, failures, true);
        console.info(
          `resume reopened-${writes}: ${JSON.stringify({ ...cases[`reopened-${writes}`], timeline: undefined })}`,
        );
      }
      if (plain !== undefined) {
        stage = `plain ${writes}`;
        cases[`plain-${writes}`] = await this.plain(plain, writes, settleMs, failures);
        console.info(
          `resume plain-${writes}: ${JSON.stringify({ ...cases[`plain-${writes}`], timeline: undefined })}`,
        );
      }
    }
    const ended = performance.now();
    const ms = (value: number | undefined) => (value === undefined ? undefined : Math.round(value));
    const table = Object.entries(cases).map(([name, read]) => ({
      case: name,
      writes: read.writes,
      firstPushSent: ms(read.firstWriteSent),
      watchesHeld: ms(read.queriesCurrent),
      lastWriteAnswered: ms(read.lastWriteAnswered),
      idle: ms(read.idle),
      secondAll: ms(read.secondAll),
      calls: read.calls,
    }));
    const columns = Object.keys(table[0] ?? {});
    const cells = (values: (string | number | undefined)[]) =>
      values.map((value) => String(value ?? "-").padStart(18)).join("");
    console.info(`resume table (ms from the network up):\n${cells(columns)}`);
    for (const line of table) console.info(cells(Object.values(line)));
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "resume",
      phase: "once",
      ops: table.length,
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
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [],
      },
      windows: Object.fromEntries(
        Object.entries(cases).map(([name, { from, to }]) => [name, [from, to]]),
      ),
      table,
      resume: cases,
    };
    for (const failure of failures) console.error(`resume: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.resume.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check resume: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private async cycles(
    url: string,
    count: number,
    settleMs: number,
    failures: string[],
  ): Promise<Record<string, Phases>> {
    const { stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const ids = (await hosted.mutation(seed, { run, count: NOTES })) as GenericId<"notes">[];
    for (const id of ids)
      await hosted.mutation(edit, { id, pos: 0, remove: 0, text: "-".repeat(FILL) });
    const frames = new Frames();
    const a = new Replica(join(stores, `resume-${run}-c`, "store.db"), url, {
      taps: frames.taps,
    });
    const length = (note: unknown) => Array.from(word(record(record(note).body).text)).length;
    const page = { run, paginationOpts: { numItems: NOTES, cursor: null } };
    const hold = async () => {
      await a.hold(list, page, (answer) => items(record(answer).page).length === NOTES);
      for (const id of ids) await a.hold(whole, { id }, (note) => length(note) >= FILL);
    };
    await a.open(true);
    await hold();
    for (const id of ids.slice(0, EDITED))
      await a.mutation(edit, { id, pos: 0, remove: 0, text: "a" });
    await a.idle();
    const cases: Record<string, Phases> = {};
    for (let cycle = 0; cycle <= count; cycle += 1) {
      const reopen = cycle === count;
      await new Promise((resolve) => setTimeout(resolve, gap(cycle)));
      if (reopen) await a.close();
      else await a.online(false);
      const wall = Date.now() / 1000;
      const from = performance.now();
      if (reopen) {
        await a.open(true);
        await hold();
      } else await a.online(true);
      const stalled = (what: string) => () =>
        failures.push(`cycle ${cycle}: ${what}: no frame for ${settleMs} ms`);
      await guarded(frames.held(from), [frames], settleMs, stalled("the watches held"));
      await guarded(a.idle(), [frames], settleMs, stalled("the device idle"));
      const idle = performance.now() - from;
      cases[reopen ? "cycle-reopened" : `cycle-${cycle}`] = {
        writes: 0,
        offlineWritesMs: 0,
        ...phases(frames.since(from), from, () => false, "embedded:pull:identity"),
        watchesAnswered: undefined,
        secondFirst: undefined,
        secondHalf: undefined,
        secondAll: undefined,
        idle,
        from: wall,
        to: Date.now() / 1000,
      };
    }
    await a.destroy();
    return cases;
  }

  private async plainCycles(
    url: string,
    count: number,
    settleMs: number,
    failures: string[],
  ): Promise<Record<string, Phases>> {
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const runs = Array.from({ length: NOTES }, (_, at) => `${run}-${at}`);
    for (const each of runs) await hosted.mutation(plainSeed, { run: each, count: 1, bytes: FILL });
    const gate = new Gate();
    const a = new ConvexClient(url, { webSocketConstructor: gate.socket });
    await Promise.all(
      runs.map(
        (each) =>
          new Promise<void>((resolve) => {
            a.onUpdate(plainPoint, { run: each, nonce: 0 }, (row) => {
              if (Array.from(word(record(row).body)).length >= FILL) resolve();
            });
          }),
      ),
    );
    for (const each of runs.slice(0, EDITED))
      await a.mutation(plainRevise, { run: each, pos: 0, text: "a" });
    const cases: Record<string, Phases> = {};
    for (let cycle = 0; cycle < count; cycle += 1) {
      await new Promise((resolve) => setTimeout(resolve, gap(cycle)));
      await gate.down();
      const wall = Date.now() / 1000;
      const from = performance.now();
      gate.rise();
      await guarded(gate.frames.held(from), [gate.frames], settleMs, () =>
        failures.push(`plain cycle ${cycle}: the watches held: no frame for ${settleMs} ms`),
      );
      const idle = performance.now() - from;
      cases[`plain-cycle-${cycle}`] = {
        writes: 0,
        offlineWritesMs: 0,
        ...phases(gate.frames.since(from), from, () => false, undefined),
        watchesAnswered: undefined,
        secondFirst: undefined,
        secondHalf: undefined,
        secondAll: undefined,
        idle,
        from: wall,
        to: Date.now() / 1000,
      };
      console.info(
        `resume plain-cycle-${cycle}: ${JSON.stringify({ ...cases[`plain-cycle-${cycle}`], timeline: undefined })}`,
      );
    }
    await a.close();
    return cases;
  }

  private async ours(
    url: string,
    writes: number,
    settleMs: number,
    failures: string[],
    reopen: boolean,
  ): Promise<Phases> {
    const { stores } = this.setting;
    const side = reopen ? "reopened" : "ours";
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const ids = (await hosted.mutation(seed, { run, count: NOTES })) as GenericId<"notes">[];
    for (const id of ids)
      await hosted.mutation(edit, { id, pos: 0, remove: 0, text: "-".repeat(FILL) });
    const frames = new Frames();
    const seconds = new Frames();
    const a = new Replica(join(stores, `resume-${run}-a`, "store.db"), url, {
      taps: frames.taps,
    });
    const b = new Replica(join(stores, `resume-${run}-b`, "store.db"), url, {
      taps: seconds.taps,
    });
    const length = (note: unknown) => Array.from(word(record(record(note).body).text)).length;
    const page = { run, paginationOpts: { numItems: NOTES, cursor: null } };
    const answered = new Map<string, number>();
    const loading = new Map<string, number>();
    for (const device of [a, b]) {
      await device.open(true);
      await device.hold(list, page, (answer) => items(record(answer).page).length === NOTES);
      for (const id of ids) await device.hold(whole, { id }, (note) => length(note) === FILL);
    }
    const edited = ids.slice(0, EDITED);
    for (const id of edited) await a.mutation(edit, { id, pos: 0, remove: 0, text: "a" });
    await a.idle();
    const expected = (at: number) =>
      FILL + 1 + Math.floor(writes / EDITED) + (at < writes % EDITED ? 1 : 0);
    const seen = edited.map(() => FILL + 1);
    const marks: { first?: number; half?: number; all?: number } = {};
    let from = 0;
    const second = Promise.withResolvers<void>();
    const show = () => {
      if (from === 0) return;
      const landed = seen.reduce((sum, held) => sum + held - FILL - 1, 0);
      const now = performance.now() - from;
      if (landed > 0) marks.first ??= now;
      if (landed >= writes / 2) marks.half ??= now;
      if (!seen.every((held, each) => held === expected(each))) return;
      marks.all ??= now;
      second.resolve();
    };
    edited.forEach((id, at) => {
      b.watch(whole, { id }, (note) => {
        seen[at] = length(note);
        show();
      });
    });
    if (reopen) {
      await a.close();
      await a.open(false);
    } else await a.online(false);
    const began = performance.now();
    for (let at = 0; at < writes; at += 1)
      await a.mutation(edit, { id: edited[at % EDITED]!, pos: 0, remove: 0, text: "x" });
    const offlineWritesMs = performance.now() - began;
    const heard = [frames, seconds];
    const stalled = (what: string) => () =>
      failures.push(`${side} ${writes}: ${what}: no frame for ${settleMs} ms`);
    let wall = Date.now() / 1000;
    let opened: number | undefined;
    let held: number | undefined;
    if (reopen) {
      await a.close();
      wall = Date.now() / 1000;
      from = performance.now();
      show();
      await a.open(true);
      opened = performance.now() - from;
      await guarded(
        Promise.all([
          a.hold(list, page, (answer) => items(record(answer).page).length === NOTES),
          ...ids.map((id) => a.hold(whole, { id }, (note) => length(note) >= FILL)),
        ]),
        heard,
        settleMs,
        stalled("the reopened device holding its watches"),
      );
      held = performance.now() - from;
    } else {
      for (const [name, args] of [
        ["list", page],
        ...ids.map((id) => [`whole ${id}`, { id }] as const),
      ] as const)
        a.watch(
          name === "list" ? list : whole,
          args,
          () => {
            if (from !== 0 && loading.has(name) && !answered.has(name))
              answered.set(name, performance.now() - from);
          },
          undefined,
          () => {
            if (from !== 0) loading.set(name, performance.now() - from);
          },
        );
      wall = Date.now() / 1000;
      from = performance.now();
      show();
      await a.online(true);
    }
    await guarded(a.idle(), heard, settleMs, stalled("the returning device idle"));
    const idle = performance.now() - from;
    await guarded(frames.held(from), heard, settleMs, stalled("the watches held"));
    await guarded(
      second.promise,
      heard,
      settleMs,
      stalled("the second device showing every write"),
    );
    const read = phases(
      frames.since(from),
      from,
      (frame) => frame.type === "Mutation" && frame.said.path === "embedded:push",
      "embedded:pull:identity",
    );
    const result: Phases = {
      writes,
      offlineWritesMs,
      ...read,
      watchesAnswered: answered.size === 0 ? undefined : Math.max(...answered.values()),
      secondFirst: marks.first,
      secondHalf: marks.half,
      secondAll: marks.all,
      idle,
      from: wall,
      to: Date.now() / 1000,
    };
    Object.assign(result, {
      watchesLoading: loading.size,
      watchesAnsweredCount: answered.size,
      opened,
      held,
    });
    await a.destroy();
    await b.destroy();
    return result;
  }

  private async plain(
    url: string,
    writes: number,
    settleMs: number,
    failures: string[],
  ): Promise<Phases> {
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const runs = Array.from({ length: NOTES }, (_, at) => `${run}-${at}`);
    for (const each of runs) await hosted.mutation(plainSeed, { run: each, count: 1, bytes: FILL });
    const gate = new Gate();
    const seconds = new Gate();
    const a = new ConvexClient(url, { webSocketConstructor: gate.socket });
    const b = new ConvexClient(url, { webSocketConstructor: seconds.socket });
    const length = (row: unknown) => Array.from(word(record(row).body)).length;
    const held = (client: ConvexClient, each: string, seen: (row: unknown) => void) =>
      client.onUpdate(plainPoint, { run: each, nonce: 0 }, seen);
    await Promise.all(
      [a, b].flatMap((client) =>
        runs.map(
          (each) =>
            new Promise<void>((resolve) => {
              held(client, each, (row) => {
                if (length(row) === FILL) resolve();
              });
            }),
        ),
      ),
    );
    const edited = runs.slice(0, EDITED);
    const expected = (at: number) =>
      FILL + Math.floor(writes / EDITED) + (at < writes % EDITED ? 1 : 0);
    const seen = edited.map(() => FILL);
    const marks: { first?: number; half?: number; all?: number } = {};
    let from = 0;
    const second = Promise.withResolvers<void>();
    const show = () => {
      if (from === 0) return;
      const landed = seen.reduce((sum, value) => sum + value - FILL, 0);
      const now = performance.now() - from;
      if (landed > 0) marks.first ??= now;
      if (landed >= writes / 2) marks.half ??= now;
      if (!seen.every((value, index) => value === expected(index))) return;
      marks.all ??= now;
      second.resolve();
    };
    edited.forEach((each, at) => {
      held(b, each, (row) => {
        seen[at] = length(row);
        show();
      });
    });
    await gate.down();
    const began = performance.now();
    const done: Promise<unknown>[] = [];
    for (let at = 0; at < writes; at += 1)
      done.push(
        a
          .mutation(plainRevise, { run: edited[at % EDITED]!, pos: 0, text: "x" })
          .catch((error: unknown) =>
            failures.push(`plain ${writes}: ${String(error).slice(0, 200)}`),
          ),
      );
    const offlineWritesMs = performance.now() - began;
    const wall = Date.now() / 1000;
    from = performance.now();
    show();
    gate.rise();
    const heard = [gate.frames, seconds.frames];
    const stalled = (what: string) => () =>
      failures.push(`plain ${writes}: ${what}: no frame for ${settleMs} ms`);
    await guarded(Promise.all(done), heard, settleMs, stalled("every mutation answered"));
    const idle = performance.now() - from;
    await guarded(gate.frames.held(from), heard, settleMs, stalled("the watches held"));
    await guarded(
      second.promise,
      heard,
      settleMs,
      stalled("the second client showing every write"),
    );
    const read = phases(
      gate.frames.since(from),
      from,
      (frame) => frame.type === "Mutation",
      undefined,
    );
    const result: Phases = {
      writes,
      offlineWritesMs,
      ...read,
      watchesAnswered: undefined,
      secondFirst: marks.first,
      secondHalf: marks.half,
      secondAll: marks.all,
      idle,
      from: wall,
      to: Date.now() / 1000,
    };
    await a.close();
    await b.close();
    return result;
  }
}
