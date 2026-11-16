/**
 * Lane 6's component gate on a preview (build2.md §7, T1 to T3), driving the bench app's chunked
 * settle module (`linear/convex/chunked.ts`) with real devices' calls and counting from the
 * function log the tail writes to `log`: at `w` writers and `k` keystrokes each, at `10k` (ten
 * times the records) and at `10w` (ten times the writers), each its own note, or at the phases
 * given (`writers:keys,...`).
 *
 * - T1: the plain value read once a call, and a check's documents and bytes net of it;
 * - T2: bytes written a settled record, the unfolded records behind the pushes by halves and by
 *   thirds, which must not grow third to third, jobs and folds a push, exits by why;
 * - T3: OCC by function and table;
 *
 * and every typed char in the settled body exactly once.
 */
import { closeSync, openSync, readSync, statSync, watch } from "node:fs";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Head } from "../../src/component/chunked/check";
import { Field } from "../../src/component/chunked/field";
import type { Snap } from "../../src/component/chunked/snapshot";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { record } from "../../src/lib/record";
import { Fold } from "../../src/sequence/chunk/fold";
import { Author } from "../../src/sequence/chunk/key";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Text } from "../../src/sequence/chunk/text";
import { Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";

const TEXT: Kind = { kind: "text" };

const create = makeFunctionReference<"mutation", { run: string; count: number }, string[]>(
  "chunked:create",
);
const view = makeFunctionReference<
  "query",
  { note: string; writer: string },
  { value: string; snap: Snap }
>("chunked:view");
const push = makeFunctionReference<
  "mutation",
  { note: string; writer: string; counter: number; records: ArrayBuffer[] },
  string[]
>("chunked:push");
const settled = makeFunctionReference<
  "query",
  { notes: string[] },
  { unfolded: number; live: number; bodies: string[] }
>("chunked:settled");
const mark = makeFunctionReference<"mutation">("sequencer:mark");

type Event = Record<string, unknown>;

/** The tail's completions, read again on each change the file watch reports. */
class Tail {
  readonly events: Event[] = [];
  #read = 0;
  #partial = "";
  readonly #waiting = new Set<() => void>();
  readonly #watch;

  constructor(private readonly log: string) {
    this.#watch = watch(log, () => {
      for (const check of this.#waiting) check();
    });
  }

  close(): void {
    this.#watch.close();
  }

  take(): Event[] {
    const size = statSync(this.log).size;
    if (size > this.#read) {
      const fresh = Buffer.alloc(size - this.#read);
      const file = openSync(this.log, "r");
      readSync(file, fresh, 0, fresh.length, this.#read);
      closeSync(file);
      this.#read = size;
      const appended = this.#partial + fresh.toString("utf8");
      const end = appended.lastIndexOf("\n") + 1;
      this.#partial = appended.slice(end);
      for (const line of appended.slice(0, end).split("\n")) {
        if (line === "") continue;
        const event = record(JSON.parse(line));
        if (event?.kind === "Completion") this.events.push(event);
      }
    }
    return this.events;
  }

  async until(reached: (events: Event[]) => boolean): Promise<void> {
    await new Promise<void>((resolve) => {
      const check = () => {
        if (!reached(this.take())) return;
        this.#waiting.delete(check);
        resolve();
      };
      this.#waiting.add(check);
      check();
    });
  }
}

class Device {
  readonly writer: Writer;
  readonly client: ConvexHttpClient;
  minted = 0;
  counter = 0;
  typed = 0;

  constructor(
    url: string,
    readonly index: number,
    run: string,
    /** The keystrokes each device of the phase types, the span of chars each owns. */
    private readonly keys: number,
  ) {
    this.writer = Writer.replica(`chunkload ${run} ${index}`);
    this.client = new ConvexHttpClient(url, { logger: false });
  }

  /** A call the transport dropped (an HTTP/2 GOAWAY, `fetch failed`) or the edge answered 5xx is
   * sent again until it is answered: a push that committed before its answer was lost answers
   * its held keys' verdicts the second time, so no char doubles. */
  static async again<T>(call: () => Promise<T>): Promise<T> {
    for (let attempt = 1; ; attempt++)
      try {
        return await call();
      } catch (error) {
        const text = String(error);
        if (!ChunkLoad.transient(text)) throw error;
        if (Number.isInteger(Math.log2(attempt)))
          process.stderr.write(`again ${attempt}: ${text.slice(0, 120)}\n`);
      }
  }

  /** A char no other device of the phase types: one code point each in the plane from U+4E00,
   * past the surrogates, which are no chars. */
  char(): string {
    let code = 0x4e00 + this.index * this.keys + this.typed;
    if (code >= 0xd800) code += 0x800;
    if (code > 0xfffd)
      throw new EmbeddedInvariantError("chunkload: more chars than the plane holds");
    this.typed += 1;
    return String.fromCodePoint(code);
  }

  /** One keystroke: the device's view, its insert at `at` of the view, one call of one record. */
  async key(note: string, at: (length: number) => number): Promise<string> {
    const writer = this.writer.hex;
    const { value, snap } = await Device.again(() => this.client.query(view, { note, writer }));
    const head = await Head.open(snap, { field: note, writer, digest: "", ops: [] }, value);
    const c = this.char();
    const edit = (text: string): string => {
      const chars = Array.from(text);
      chars.splice(at(chars.length), 0, c);
      return chars.join("");
    };
    const counter = { next: this.minted };
    let ops: Op[];
    const field = head.field;
    if (field === undefined) {
      const seed = Field.seed(value);
      ops = Fold.diff(
        TEXT,
        Fold.alone(seed.router, [seed.chunk]),
        edit(seed.chunk.text.render()),
        Author.device("own"),
        counter,
        0,
      ).flatMap((edited) => edited.ops);
    } else {
      const chunks = await field.all();
      const text = new Text(chunks.flatMap((chunk) => chunk.text.segs));
      ops = Field.spell(
        Fold.diff(
          TEXT,
          Fold.alone(field.router, chunks),
          edit(text.render()),
          Author.device(head.own),
          counter,
          0,
        ).flatMap((edited) => edited.ops),
        head.own,
      );
    }
    this.minted = counter.next;
    const records = [new Row(ops).encode().slice().buffer];
    await Device.again(() =>
      this.client.mutation(push, { note, writer, counter: this.counter, records }),
    );
    this.counter += 1;
    return c;
  }
}

interface Phase {
  readonly label: string;
  readonly writers: number;
  readonly keys: number;
  readonly from: number;
  readonly to: number;
  readonly seconds: number;
  /** When the next phase began, or the mark: the jobs of this one that end after it settled count
   * to here. */
  until: number;
  readonly typed: string[];
  readonly body: string;
}

const messages = (event: Event): string[][] =>
  (Array.isArray(event.logLines) ? event.logLines : []).flatMap((line: unknown) => {
    const held: unknown =
      typeof line === "object" && line !== null ? Reflect.get(line, "messages") : line;
    return Array.isArray(held)
      ? [held.map(String)]
      : typeof held === "string"
        ? [held.split(" ")]
        : [];
  });

const name = (event: Event): string => {
  const { componentPath, identifier } = event;
  const id = typeof identifier === "string" ? identifier.replace(/\.js:/, ":") : "?";
  return typeof componentPath === "string" && componentPath !== "" ? `${componentPath}/${id}` : id;
};

const usage = (event: Event, key: string): number => {
  const stats = event.usageStats;
  const value: unknown = typeof stats === "object" && stats !== null ? Reflect.get(stats, key) : 0;
  return typeof value === "number" ? value : 0;
};

const mean = (values: readonly number[]): number =>
  values.length === 0
    ? 0
    : Math.round((values.reduce((a, b) => a + b, 0) / values.length) * 100) / 100;

export class ChunkLoad {
  static async run(
    url: string,
    log: string,
    writers: number,
    keys: number,
    given?: string,
  ): Promise<boolean> {
    const tail = new Tail(log);
    const hosted = new ConvexHttpClient(url, { logger: false });
    const live = new ConvexClient(url, { logger: false });
    const phases: Phase[] = [];
    const progress: { label: string; note: string; typed: string[] } = {
      label: "",
      note: "",
      typed: [],
    };
    const alarm = (): void => {
      void ChunkLoad.abandoned(hosted, progress).finally(() => process.exit(142));
    };
    process.once("SIGALRM", alarm);
    try {
      const planned: (readonly [string, number, number])[] =
        given === undefined
          ? [
              ["w k", writers, keys],
              ["w 10k", writers, keys * 10],
              ["10w k", writers * 10, keys],
            ]
          : given.split(",").map((each) => {
              const [w = "0", k = "0"] = each.split(":");
              return [`${w}w ${k}k`, Number(w), Number(k)] as const;
            });
      for (const [label, w, k] of planned) {
        const run = `${label}-${Date.now()}`;
        const [note] = await Device.again(() => hosted.mutation(create, { run, count: 1 }));
        if (note === undefined) return false;
        const last = phases[phases.length - 1];
        if (last !== undefined) last.until = Date.now() / 1000;
        const devices = Array.from({ length: w }, (_, at) => new Device(url, at, run, k));
        const typed: string[] = [];
        progress.label = label;
        progress.note = note;
        progress.typed = typed;
        const from = Date.now() / 1000;
        let seed = 7;
        const random = (n: number): number => {
          seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
          return seed % n;
        };
        await Promise.all(
          devices.map(async (device) => {
            for (let n = 0; n < k; n += 1)
              typed.push(await device.key(note, (len) => random(len + 1)));
          }),
        );
        progress.typed = typed;
        const body = await ChunkLoad.settle(live, note);
        const to = Date.now() / 1000;
        phases.push({
          label,
          writers: w,
          keys: k,
          from,
          to,
          seconds: to - from,
          until: Number.POSITIVE_INFINITY,
          typed,
          body,
        });
        process.stdout.write(
          `${JSON.stringify({ phase: label, writers: w, keys: k, seconds: Math.round(to - from), ...ChunkLoad.oracle(typed, body) })}\n`,
        );
      }
      const before = tail.take().filter((event) => event.identifier === "sequencer:mark").length;
      const last = phases[phases.length - 1];
      if (last !== undefined) last.until = Date.now() / 1000;
      await Device.again(() => hosted.mutation(mark, {}));
      await tail.until(
        (events) => events.filter((event) => event.identifier === "sequencer:mark").length > before,
      );
      let pass = true;
      for (const phase of phases) {
        const line = ChunkLoad.count(phase, tail.take());
        pass &&= line.pass === true;
        process.stdout.write(`${JSON.stringify(line)}\n`);
      }
      return pass;
    } catch (error) {
      process.off("SIGALRM", alarm);
      await ChunkLoad.abandoned(hosted, progress);
      throw error;
    } finally {
      process.off("SIGALRM", alarm);
      tail.close();
      await live.close();
    }
  }

  static transient(text: string): boolean {
    return text.includes("fetch failed") || /\b50[234]\b/.test(text);
  }

  /** The settled answer of `note`, ended by the event: the subscription's answer with nothing
   * unfolded and no job live. A transport failure of the subscription opens it again. */
  static settle(live: ConvexClient, note: string): Promise<string> {
    return new Promise<string>((resolve, reject) => {
      const open = (): void => {
        let off = (): void => undefined;
        off = live.onUpdate(
          settled,
          { notes: [note] },
          (answer) => {
            const { unfolded, bodies } = answer;
            if (unfolded !== 0 || answer.live !== 0) return;
            off();
            resolve(bodies[0] ?? "");
          },
          (error) => {
            off();
            if (ChunkLoad.transient(String(error))) open();
            else reject(error);
          },
        );
      };
      open();
    });
  }

  /** Every typed char in the body exactly once: how many are not, and the body's length against
   * the chars typed. */
  static oracle(
    typed: readonly string[],
    body: string,
  ): { typed: number; chars: number; wrong: number } {
    const chars = Array.from(body);
    const counts = new Map<string, number>();
    for (const c of chars) counts.set(c, (counts.get(c) ?? 0) + 1);
    const wrong =
      typed.filter((c) => counts.get(c) !== 1).length + (chars.length === typed.length ? 0 : 1);
    return { typed: typed.length, chars: chars.length, wrong };
  }

  /** The harness's alarm: what the phase in flight holds, its oracle against the body read now. */
  static async abandoned(
    hosted: ConvexHttpClient,
    progress: { label: string; note: string; typed: string[] },
  ): Promise<void> {
    const line: Record<string, unknown> = { alarm: progress.label, typed: progress.typed.length };
    try {
      const { unfolded, live, bodies } = await hosted.query(settled, { notes: [progress.note] });
      Object.assign(line, { unfolded, live }, ChunkLoad.oracle(progress.typed, bodies[0] ?? ""));
    } catch (error) {
      line.unread = String(error).slice(0, 160);
    }
    process.stdout.write(`${JSON.stringify(line)}\n`);
  }

  static count(phase: Phase, all: readonly Event[]): Record<string, unknown> {
    const events = all.filter((event) => {
      const at = Number(event.timestamp);
      return at >= phase.from && at <= phase.until;
    });
    const checks: { docs: number; bytes: number; own: number; bodies: number; rows: number }[] = [];
    const foldings: {
      at: number;
      took: number;
      records: number;
      component: number;
      docs: number;
      chars: number;
    }[] = [];
    let links = 0;
    let records = 0;
    let folds = 0;
    let idle = 0;
    let behind = 0;
    let unseen = 0;
    let failed = 0;
    const exits = new Map<string, number>();
    const decides = new Map<string, number>();
    const occ = new Map<string, number>();
    const byName = new Map<
      string,
      { runs: number; docs: number; bytes: number; written: number }
    >();
    const backlog: number[] = [];
    let logged = 0;
    let folded = 0;
    for (const event of [...events].sort((a, b) => Number(a.timestamp) - Number(b.timestamp))) {
      const id = name(event);
      const held = byName.get(id) ?? { runs: 0, docs: 0, bytes: 0, written: 0 };
      if (event.willRetry !== true) held.runs += 1;
      held.docs += usage(event, "databaseReadDocuments");
      held.bytes += usage(event, "databaseReadBytes");
      held.written += usage(event, "databaseWriteBytes");
      byName.set(id, held);
      if (typeof event.occInfo === "object" && event.occInfo !== null) {
        const table: unknown = Reflect.get(event.occInfo, "tableName");
        const source: unknown = Reflect.get(event.occInfo, "writeSource");
        const key = `${id} × ${typeof source === "string" ? source.replace(/\.js:/, ":") : "?"} on ${typeof table === "string" ? table : "?"}`;
        occ.set(key, (occ.get(key) ?? 0) + 1);
      }
      if (id === "chunked:push" && event.willRetry !== true) {
        logged += 1;
        backlog.push(logged - folded);
      }
      for (const words of messages(event)) {
        const [tag = "", a = "0", b = "0", c = "0"] = words.map((word) =>
          word.replace(/^'|'$/g, ""),
        );
        if (tag === "chunk-decide") {
          const key = `${event.willRetry === true ? "retried " : ""}${a} ${b === "0" ? "fresh" : "stale"}`;
          decides.set(key, (decides.get(key) ?? 0) + 1);
        }
        if (event.willRetry === true) continue;
        if (tag === "chunk-check")
          checks.push({
            docs: Number(a),
            bytes: Number(b),
            own: Number(c),
            bodies: Number(words[4] ?? 0),
            rows: Number(words[5] ?? 0),
          });
        else if (tag === "chunk-fold") {
          folds += 1;
          records += Number(a);
          folded += Number(a);
          const took = typeof event.executionTime === "number" ? event.executionTime : 0;
          foldings.push({
            at: Number(event.timestamp),
            took,
            records: Number(a),
            component: Number(words[4] ?? 0),
            docs: Number(words[5] ?? 0),
            chars: Number(words[6] ?? 0),
          });
          links += 1;
        } else if (tag === "chunk-idle") idle += 1;
        else if (tag === "chunk-behind") behind += 1;
        else if (tag === "chunk-unseen") unseen += 1;
        else if (tag === "chunk-failed") failed += 1;
        else if (tag === "chunk-exit") exits.set(a, (exits.get(a) ?? 0) + 1);
      }
    }
    const thirds = <T>(values: readonly T[], of: (value: T) => number): number[] => {
      const third = Math.ceil(values.length / 3);
      return [0, 1, 2].map((at) => mean(values.slice(at * third, (at + 1) * third).map(of)));
    };
    let flying = 0;
    for (const fold of foldings) {
      let n = 0;
      for (const other of foldings)
        if (other.at - other.took <= fold.at && other.at >= fold.at - fold.took) n += 1;
      flying = Math.max(flying, n);
    }
    const gaps: number[] = [];
    for (let at = 1; at < foldings.length; at++) {
      const prev = foldings[at - 1];
      const next = foldings[at];
      if (prev !== undefined && next !== undefined)
        gaps.push(Math.round((next.at - next.took - prev.at) * 1000));
    }
    const pushes = byName.get("chunked:push")?.runs ?? 0;
    const settles = byName.get("chunked:settle")?.runs ?? 0;
    const settleWritten = byName.get("chunked:settle")?.written ?? 0;
    const half = Math.floor(backlog.length / 2);
    const lag = thirds(backlog, (n) => n);
    const [first = 0, second = 0, third = 0] = lag;
    const grows = first < second && second < third;
    const { wrong } = ChunkLoad.oracle(phase.typed, phase.body);
    return {
      gate: "chunkload",
      phase: phase.label,
      writers: phase.writers,
      keys: phase.keys,
      pushes,
      seconds: Math.round(phase.seconds),
      t1: {
        checks: checks.length,
        "documents a check": mean(checks.map((check) => check.docs)),
        "bytes a check": mean(checks.map((check) => check.bytes)),
        "own rows a check": mean(checks.map((check) => check.own)),
        "chunks a check": mean(checks.map((check) => check.bodies)),
        "own row record bytes a check": mean(checks.map((check) => check.rows)),
        "checks behind": behind,
        "push documents a call":
          pushes === 0 ? 0 : mean([(byName.get("chunked:push")?.docs ?? 0) / pushes]),
      },
      t2: {
        "bytes written a settled record": records === 0 ? 0 : Math.round(settleWritten / records),
        "records settled": records,
        "unfolded behind a push, first half": mean(backlog.slice(0, half)),
        "unfolded behind a push, second half": mean(backlog.slice(half)),
        "unfolded behind a push, by thirds": lag,
        "unfolded behind a push grows by thirds": grows,
        "records a fold, by thirds": thirds(foldings, (fold) => fold.records),
        "fold execution ms, by thirds": thirds(foldings, (fold) => fold.took * 1000),
        "fold execution ms a record":
          records === 0
            ? 0
            : mean([foldings.reduce((n, fold) => n + fold.took * 1000, 0) / records]),
        "ms from a fold's end to the next's start, by thirds": thirds(gaps, (gap) => gap),
        "component bytes written a fold": mean(foldings.map((fold) => fold.component)),
        "component documents written a fold": mean(foldings.map((fold) => fold.docs)),
        "body chars at the last fold": foldings[foldings.length - 1]?.chars ?? 0,
        "folds in flight, most": flying,
        "links a fold": folds === 0 ? 0 : mean([links / folds]),
        "jobs a push": pushes === 0 ? 0 : mean([settles / pushes]),
        "folds a push": pushes === 0 ? 0 : mean([folds / pushes]),
        "jobs a second": mean([settles / phase.seconds]),
        idle,
        failed,
        exits: Object.fromEntries(exits),
        folding: Object.fromEntries(decides),
        "decided again in the transaction": unseen,
      },
      t3: Object.fromEntries(occ),
      functions: Object.fromEntries(byName),
      wrong,
      pass: wrong === 0 && occ.size === 0 && failed === 0 && !grows,
    };
  }
}
