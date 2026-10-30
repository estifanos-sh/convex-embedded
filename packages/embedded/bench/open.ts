import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import { Hop } from "./reload";
import { record } from "./runner/json.ts";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Snapshot } from "../../../docs/spec/fields/feeds.yaml";
import type { Order, Staged } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const typeAll = makeFunctionReference<"mutation">("notes:typeAll");
const text = makeFunctionReference<"query">("notes:text");

/** What the hop delays each frame by, each way, so each round trip is one the wire order shows. */
const LAG = 50;
/** The notes opened in turn, each while the close of the one before is on the wire. */
const ROUNDS = 5;
/** Each note's body, typed in as many writes, so its field stands past seq 0 and installs a snapshot. */
const CHUNKS = ["the body of a note ", "the device holds nothing of, ", "opened at last"];

/** One open's wire facts, in the order the device sent and received them. */
type Opening = {
  /** Whether the close of the note before was on the wire when the open was asked. */
  closing: boolean;
  /** Whether the open's read went before that close answered. */
  overtook: boolean;
  /** Whether the snapshot's `open` went before the page's hold answered. */
  beside: boolean;
  /**
   * The open's sequential round trips before its rows show (the note's plain text, a field at seq
   * 0 its row carries, read by a second query asked once the body's read is on the wire), and
   * before its body.
   */
  rows: number;
  body: number;
  /** When the rows showed and the body did, from the open. */
  rowsMs: number | undefined;
  ms: number;
};

/**
 * The `open` product check: an online device opens a note it holds nothing of, whose body is a
 * collaborative text, while the close of the note it held before is on the wire, over a hop that
 * delays each frame `LAG` ms each way. Each of `ROUNDS` opens counts its critical path off the wire
 * order: the read goes before the close answers ({@link Order}), the snapshot's `open` goes in the
 * flush that holds the page ({@link Snapshot}), the rows, read by a query asked once the body's
 * read is on the wire, show once their own read answers, which waits for neither the body's read
 * nor its hold ({@link Order}), before their hold does ({@link Staged}), and the body after two
 * round trips, a read and the hold beside the snapshot's open. A round trip is a request on the path sent only once an answer to an earlier
 * one arrived; rows that show count the round trips of the requests answered before they did.
 *
 * It writes `PREFIX.backend.SCALE.open.json` and exits 1 when red.
 */
export class OpenCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "open");
    let phase = "seed";
    const guard = setTimeout(
      () => verdict.fail(`the open check stalled past its guard at ${phase}`),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const ids = (await hosted.mutation(seed, { run, count: ROUNDS + 1 })) as string[];
    for (const chunk of CHUNKS) await hosted.mutation(typeAll, { ids, text: chunk });
    const expected = CHUNKS.join("");

    const wire = new Trace();
    const hop = new Hop(new URL(url), LAG, LAG);
    const via = await hop.open();
    const device = new Replica(join(stores, `open-${run}.db`), via, {
      taps: { sent: (frame) => wire.sent(frame), received: (frame) => wire.received(frame) },
    });
    await device.open(true);
    phase = "first";
    const [first] = ids;
    // A fresh deployment grants no read before its first hold makes its key: the first note is
    // held before any open is counted.
    let stops = [device.watch<string | null>(text, { id: first ?? "" }, () => {})];
    const stop = (): void => {
      for (const halt of stops.splice(0)) halt();
    };
    await device.until<string | null>(text, { id: first ?? "" }, (body) => body === expected);
    await device.idle();

    const opens: Opening[] = [];
    const failures: string[] = [];
    for (const id of ids.slice(1)) {
      phase = `open ${opens.length}`;
      const closed = wire.next("close");
      stop();
      await closed;
      const asked = wire.mark();
      const started = performance.now();
      let shown = (): void => {};
      const showing = new Promise<void>((resolve) => (shown = resolve));
      let rowsAt: number | undefined;
      let rowsMs: number | undefined;
      const reading = wire.next("read");
      stops = [
        device.watch<string | null>(text, { id }, (body) => {
          if (body === expected) shown();
        }),
      ];
      await reading;
      stops.push(
        device.watch<string | null>(text, { id, plain: true }, (plain) => {
          if (plain === null || rowsAt !== undefined) return;
          rowsAt = wire.mark();
          rowsMs = Math.round(performance.now() - started);
        }),
      );
      const late = new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs));
      if (!(await Promise.race([showing.then(() => true), late]))) {
        failures.push(`${phase}: the body did not show within ${settleMs} ms`);
        break;
      }
      const ms = Math.round(performance.now() - started);
      opens.push({ ...wire.opening(asked, rowsAt), rowsMs, ms });
      phase = `idle ${opens.length}`;
      await device.idle();
    }
    stop();
    await device.close();
    hop.close();
    clearTimeout(guard);

    for (const [index, opening] of opens.entries()) {
      if (!opening.closing)
        failures.push(
          `open ${index}: no close was on the wire when it was asked, so it measured none`,
        );
      if (!opening.overtook) failures.push(`open ${index}: its read waited for the close's answer`);
      if (!opening.beside)
        failures.push(`open ${index}: the snapshot's open waited for the page's hold`);
      if (opening.rows !== 1)
        failures.push(`open ${index}: the rows showed after ${opening.rows} round trips, not 1`);
      if (opening.body !== 2)
        failures.push(`open ${index}: the body showed after ${opening.body} round trips, not 2`);
    }
    const sorted = opens.map((opening) => opening.ms).sort((a, b) => a - b);
    const rowsSorted = opens.map((opening) => opening.rowsMs ?? Infinity).sort((a, b) => a - b);
    const report = {
      browser: "node",
      rows: [],
      scale,
      lag: LAG,
      opens,
      medianMs: sorted[Math.floor(sorted.length / 2)],
      medianRowsMs: rowsSorted[Math.floor(rowsSorted.length / 2)],
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.open.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check open: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check open: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}

/** A request on an open's path, or a close: when it went, and when its answer arrived. */
type Asked = { kind: string; sent: number; answered: number | undefined };

/** The frames the device sent and received, numbered in the order they crossed. */
class Trace {
  private clock = 0;
  private readonly asked: Asked[] = [];
  /** Each request on the wire by its mutation's request id, or its read's query id. */
  private readonly mutations = new Map<number, Asked>();
  private readonly queries = new Map<number, Asked>();
  private readonly waiting = new Map<string, (() => void)[]>();

  /** The point an open is asked at. */
  mark(): number {
    this.clock += 1;
    return this.clock;
  }

  /** Resolves once the device sends its next request of `kind`. */
  next(kind: string): Promise<void> {
    return new Promise((resolve) => {
      const waiting = this.waiting.get(kind) ?? [];
      waiting.push(resolve);
      this.waiting.set(kind, waiting);
    });
  }

  sent(text: string): void {
    this.clock += 1;
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    if (frame.type === "Mutation" && typeof frame.requestId === "number") {
      const kind = Trace.kind(frame.args);
      const named =
        frame.udfPath === "embedded:page" && (kind === "hold" || kind === "close")
          ? kind
          : frame.udfPath === "embedded:push" && kind === "open"
            ? "snapshot"
            : undefined;
      if (named !== undefined) this.mutations.set(frame.requestId, this.ask(named));
    }
    if (frame.type !== "ModifyQuerySet" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications) {
      if (!record(change) || change.type !== "Add" || typeof change.queryId !== "number") continue;
      if (change.udfPath !== "embedded:pull") continue;
      const kind = Trace.kind(change.args);
      if (kind === "open") this.queries.set(change.queryId, this.ask("read"));
      if (kind === "snapshot") this.queries.set(change.queryId, this.ask("page"));
    }
  }

  received(text: string): void {
    this.clock += 1;
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    if (frame.type === "MutationResponse" && typeof frame.requestId === "number") {
      const asked = this.mutations.get(frame.requestId);
      if (asked !== undefined) asked.answered ??= this.clock;
    }
    if (frame.type !== "Transition" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications) {
      if (!record(change) || change.type !== "QueryUpdated" || typeof change.queryId !== "number")
        continue;
      const asked = this.queries.get(change.queryId);
      if (asked !== undefined) asked.answered ??= this.clock;
    }
  }

  /**
   * The open asked at `at`: its read, hold, snapshot open and snapshot pages, each request's round
   * trip one past the answers of the path that arrived before it went, and its rows, shown at
   * `rows`, after the deepest round trip answered before then (0 when they never showed).
   */
  opening(at: number, rows: number | undefined): Omit<Opening, "rowsMs" | "ms"> {
    const close = this.asked.findLast((asked) => asked.kind === "close" && asked.sent < at);
    const path = this.asked.filter((asked) => asked.sent > at && asked.kind !== "close");
    const read = path.find((asked) => asked.kind === "read");
    const hold = path.find((asked) => asked.kind === "hold");
    const snapshot = path.find((asked) => asked.kind === "snapshot");
    const trip = (asked: Asked | undefined): number =>
      asked === undefined
        ? 0
        : path.filter((before) => before.answered !== undefined && before.answered < asked.sent)
            .length + 1;
    const pages = path.filter((asked) => asked.kind === "page");
    return {
      closing: close !== undefined && (close.answered === undefined || close.answered > at),
      overtook: read !== undefined && close?.answered !== undefined && read.sent < close.answered,
      beside:
        snapshot !== undefined && (hold?.answered === undefined || snapshot.sent < hold.answered),
      rows: Math.max(
        0,
        ...path
          .filter(
            (asked) => asked.answered !== undefined && rows !== undefined && asked.answered < rows,
          )
          .map(trip),
      ),
      body: Math.max(trip(hold), trip(snapshot), ...pages.map(trip)),
    };
  }

  private ask(kind: string): Asked {
    const asked: Asked = { kind, sent: this.clock, answered: undefined };
    this.asked.push(asked);
    for (const resolve of this.waiting.get(kind)?.splice(0) ?? []) resolve();
    return asked;
  }

  private static kind(args: unknown): string {
    const first: unknown = Array.isArray(args) ? args[0] : undefined;
    const request = record(first) && record(first.request) ? first.request : first;
    return record(request) && typeof request.kind === "string" ? request.kind : "";
  }
}
