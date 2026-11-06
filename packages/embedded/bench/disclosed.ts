import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { EmbeddedError } from "../src/lib/error";
import { unbase64 } from "../src/lib/base64";
import { Reader } from "../src/lib/reader";
import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Capability, Returned } from "../../../docs/spec/fields/disclosure.yaml";

const seed = makeFunctionReference<"mutation">("titles:seed");
const ids = makeFunctionReference<"query">("titles:ids");
const pair = makeFunctionReference<"query">("titles:pair");
const one = makeFunctionReference<"query">("titles:one");

/** What the device's `embedded:pull` answers disclosed of one row's title. */
interface Seen {
  /** Merge entries naming the title at a seq, rather than lazily. */
  disclosed: number;
  /** Carried opens of the title (`opened`). */
  carried: number;
}

const Zero: Seen = { disclosed: 0, carried: 0 };

/**
 * The `disclosed` product check: {@link Capability} and {@link Returned}, against the private backend
 * `run.ts --venue backend` deployed the bench's application to. Two titles of a run, each a
 * collaborative text past seq 0; a device on the addon, fresh for each variant, holds
 * `titles:pair`, whose handler reads both rows and returns only the first: `returned` hands the
 * first row back whole with its title unread, `read` reads the first's title. Every
 * `embedded:pull` answer the device receives is counted for each row: the second row's title is
 * never disclosed at a seq nor carried, and offline a query of it is refused
 * `EMBEDDED_FIELD_PENDING`, as the first's is under `read`.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.disclosed.json` and exits 1 when red.
 */
export class DisclosedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "disclosed");
    verdict.watch();
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    await hosted.mutation(seed, { run, n: 0, title: "the first title, returned" });
    await hosted.mutation(seed, { run, n: 1, title: "the second title, read and never returned" });
    const listed = (await hosted.query(ids, { run })) as { id: GenericId<"titles"> }[];
    const [first, second] = listed.map(({ id }) => id);
    if (first === undefined || second === undefined)
      throw new Error("disclosed: the seed made no two titles");
    const counts: Record<string, Record<string, Seen>> = {};
    for (const read of [false, true]) {
      const variant = read ? "read" : "returned";
      stage = variant;
      const seen = new Map<string, Seen>([
        [first, { disclosed: 0, carried: 0 }],
        [second, { disclosed: 0, carried: 0 }],
      ]);
      const device = new Replica(join(stores, `disclosed-${run}-${variant}.db`), url, {
        taps: { sent: () => undefined, received: (text) => DisclosedCheck.count(text, seen) },
      });
      await device.open(true);
      let stop = (): void => undefined;
      const answered = await Promise.race([
        new Promise<true>((resolve) => {
          stop = device.watch<unknown>(pair, { run, read }, (answer) => {
            if (answer !== null) resolve(true);
          });
        }),
        new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
      ]);
      if (answered === undefined)
        failures.push(`${variant}: the device's watch did not answer within ${settleMs} ms`);
      await device.idle();
      await device.online(false);
      const shown = await device.query(one, { id: first }).then(
        (title) => title,
        (error: unknown) => error,
      );
      if (read ? !DisclosedCheck.pending(shown) : typeof shown !== "string")
        failures.push(`${variant}: offline, the first row's title answered ${String(shown)}`);
      const withheld = await device.query(one, { id: second }).then(
        (title) => title,
        (error: unknown) => error,
      );
      if (!DisclosedCheck.pending(withheld))
        failures.push(
          `${variant}: offline, the unreturned row's title answered ${JSON.stringify(String(withheld)).slice(0, 120)}, not EMBEDDED_FIELD_PENDING`,
        );
      const other = seen.get(second);
      if (other !== undefined && (other.disclosed > 0 || other.carried > 0))
        failures.push(
          `${variant}: the unreturned row's title was disclosed ${other.disclosed} times and carried ${other.carried}`,
        );
      stop();
      counts[variant] = { returned: seen.get(first) ?? Zero, unreturned: other ?? Zero };
      await device.destroy();
    }
    const ended = performance.now();
    clearTimeout(guard);
    console.log(`disclosed: ${JSON.stringify(counts)}`);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "disclosed",
      phase: "once",
      ops: 2,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      counts,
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
    };
    for (const failure of failures) console.error(`disclosed: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.disclosed.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private static pending(answer: unknown): boolean {
    return answer instanceof EmbeddedError && answer.code === "EMBEDDED_FIELD_PENDING";
  }

  /** Counts each row's title as the `embedded:pull` answers in frame `text` name it. */
  private static count(text: string, seen: ReadonlyMap<string, Seen>): void {
    const frame = record(JSON.parse(text));
    if (frame?.type !== "Transition" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications) {
      const value = record(record(change)?.value);
      if (value === undefined || !Array.isArray(value.pages)) continue;
      const places: (string | undefined)[] = [];
      for (const page of value.pages) {
        const changes = record(page)?.changes;
        for (const row of Array.isArray(changes) ? changes : []) {
          const named = record(row);
          const merge = named?.merge;
          for (const entry of Array.isArray(merge) ? merge : [])
            places.push(DisclosedCheck.entry(named?.rowId, entry, seen));
        }
      }
      const packed = record(value.opened)?.$bytes;
      if (typeof packed !== "string") continue;
      const reader = new Reader(unbase64(packed));
      for (let count = reader.count(); count > 0; count--) {
        const held = seen.get(places[reader.count()] ?? "");
        if (held !== undefined) held.carried += 1;
      }
    }
  }

  private static entry(rowId: unknown, entry: unknown, seen: ReadonlyMap<string, Seen>) {
    const named = record(entry);
    if (typeof rowId !== "string" || named?.field !== "title") return undefined;
    const held = seen.get(rowId);
    if (held === undefined) return undefined;
    if (typeof named.seq === "number" && named.seq > 0) held.disclosed += 1;
    return rowId;
  }
}
