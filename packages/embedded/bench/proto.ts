import { type ChildProcessWithoutNullStreams, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";

import { ConvexClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { Meter } from "../src/component/meter";
import { Lineage } from "../src/component/sequenced/lineage";
import { Diff } from "../src/sequence/diff";
import { Pager } from "../src/sequence/digest";
import { Writer as Author } from "../src/sequence/id";
import { type Fix, Lanes, type Own, type Row as Placed } from "../src/sequence/lanes";
import {
  decodeEntry,
  type Edit,
  encodeRecord,
  type Entry,
  type Record as Rec,
  recordMinted,
} from "../src/sequence/op";
import type { Kind } from "../src/sequence/schema";
import { State, VIEW } from "../src/sequence/state";
import { Pieces } from "../src/sequence/text/pieces";
import { Values } from "../src/sequence/values";
import { Kinds } from "../src/server/kinds";
import schema from "./linear/convex/schema";
import { Apps } from "./walker/apps";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Wire } from "./linear/wire";

/**
 * Protocol v19's prototype (`crates/proto`, `src/sequence`) against the private backend
 * `tool bench --venue backend` deployed the bench's application to. Each device is a process of
 * the Rust device (`crates/proto/examples/device.rs`), its store on disk, driven here over a
 * Convex client whose socket bytes are counted. The scale is the field's size: each field is
 * seeded with that many characters in runs of `EMBEDDED_PROTO_RUN` (default 1: every character
 * its own group, as a document typed one record a keystroke holds it), and every device installs
 * the seeded field from a snapshot before it is timed.
 *
 * - `proto-keystrokes`: one device types `operations` keystrokes at the end of a field, each
 *   awaited until the deployment committed it (its push latency), its feed subscribed.
 * - `proto-catch-up`: a device holding the field goes offline while another types `operations`
 *   keystrokes; timed from its return until its feed reached the head. A fresh device then installs
 *   a snapshot instead, timed apart.
 * - `proto-converge`: three devices type `operations` keystrokes each at random places at once;
 *   timed until every device's feed reached the head. Every device's view, canonical text and root
 *   must equal the deployment's.
 * - `proto-head`: two devices type `operations` keystrokes each at random places at once, every
 *   fourth of the first device's through a handler that writes the keystroke upper-cased (a value
 *   the device did not author, so the outcome is Head); as `proto-converge`, and each Head record's
 *   archived after-image must be the one the device rendered when it wrote.
 * - `proto-fields`: one replica types into two fields in turn while a second types into the first:
 *   one counter and one admission cursor across the replica's fields (finding 8).
 * - `proto-typists-N` (and `proto-typists-N-fields-F`, typist i in field i mod F): N devices type
 *   `operations` keystrokes each into one field as people do:
 *   each at its own rate of 5 to 8 keystrokes a second, Poisson arrivals, runs at a cursor that
 *   now and then jumps, an occasional backspace. A keystroke is authored when it arrives, whatever
 *   is still in flight, and its latency runs from its arrival until its push settles. As
 *   `proto-converge`, every device must end equal to the deployment.
 * - `proto-install`: `proto-typists-3`, the first typist installing the head again every 25
 *   keystrokes while its records are in flight, so `open` answers pending records under lag.
 * - `proto-floor`: the platform's own floor on the deployment, `operations` samples each, one at a
 *   time: an empty mutation's round trip, one with one and with three nested `ctx.runMutation`
 *   calls, and a row written through one component call until a second client's subscription
 *   shows it.
 * - `proto-refuse`: `proto-typists-3`, every fifth of the first typist's keystrokes through a
 *   handler that throws: that record settles rejected and the rest of its batch applies.
 * - `proto-split`: `proto-typists-3`, each batch pushed under a read budget of a few records, so
 *   a batch splits at a record boundary across calls.
 * - `proto-kinds`: every kind but plain text under the sequenced push: three replicas apply the
 *   kinds harness's edit mix (`walker/apps.ts`) to one row of the bench app's `kinds` table, each
 *   edit a `kinds:edit` record in a batch of one to three, the device the kinds engine's state,
 *   view and lanes in process; every seventh of the first replica's edits writes another value than
 *   it sends, so its outcome is Head. Every replica's canonical value, view and root must equal the
 *   deployment's.
 *
 * Every keystroke goes through the sequenced push (finding 30): its push decides the outcome
 * against `B` from the immutable copy and queues the record, and the field's sequencer chain, an
 * action, places it. Beside each push's latency the report gives each keystroke's canonical
 * latency, until its own entry reached its device through the feed.
 *
 * A socket the deployment closes because a push lost its optimistic concurrency retries (1013,
 * `OptimisticConcurrencyControlFailure`) is opened again at once, not after the client's
 * reconnect backoff: the push is sent again on the new socket, and its receipt keeps that
 * idempotent (finding 22).
 *
 * It writes `PREFIX.backend.NOTES.WORKLOAD.json` as `bench/replication.ts` does, with the wire's
 * bytes, the push latencies, the devices' counted heaps, the outcomes and the deployment's page
 * counts beside the row.
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const workload = env.EMBEDDED_LINEAR_PHASE;
const scale = Number(env.EMBEDDED_LINEAR_SCALES ?? 200);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const run = Number(env.EMBEDDED_PROTO_RUN ?? 1);
const out = env.EMBEDDED_LINEAR_OUT;
const spread = /^proto-typists-(\d+)(?:-fields-(\d+))?$/.exec(workload ?? "");
const typists =
  spread?.[1] ??
  (["proto-install", "proto-refuse", "proto-split"].includes(workload ?? "") ? "3" : undefined);
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/replication");
const binary = env.EMBEDDED_PROTO_DEVICE;
if (url === undefined || workload === undefined || binary === undefined)
  throw new Error(
    "the proto bench needs EMBEDDED_BENCH_URL, EMBEDDED_LINEAR_PHASE and EMBEDDED_PROTO_DEVICE",
  );

const create = makeFunctionReference<"mutation">("keystrokes:create");
const seed = makeFunctionReference<"mutation">("proto:seed");
const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const pushUnder = makeFunctionReference<"mutation">("proto:pushUnder");
/** Documents a `pushUnder` call may read: a refusal's reserve and a few records' pushes. */
const UNDER = (Meter.SETTLE.documentsRead ?? 0) + 32;
const floorEmpty = makeFunctionReference<"mutation">("proto:floorEmpty");
const floorNested = makeFunctionReference<"mutation">("proto:floorNested");
const floorWrite = makeFunctionReference<"mutation">("proto:floorWrite");
const floorLatest = makeFunctionReference<"query">("proto:floorLatest");

/** The application's handler a record runs: as written, upper-cased (Head), or one that throws. */
type Handler = "type" | "shout" | "fail";
const stats = makeFunctionReference<"query">("proto:stats");
const notesSeed = makeFunctionReference<"mutation">("notes:seed");
const kindsSeed = makeFunctionReference<"mutation">("kinds:seed");
const kindsGet = makeFunctionReference<"query">("kinds:get");
const kindsEdit = makeFunctionReference<"mutation">("kinds:edit");
type Params = [number, number, number, number];
/** The runtime every request to the product's endpoints carries: its wire contract. */
const runtime = { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID };
/** Each field's row, by the `fieldRef` its devices name it by. */
const rows = new Map<string, string>();
const disclose = makeFunctionReference<"query">("proto:disclose");

const FEED_PAGE = 256;
const SEED_BATCH = 10_000;
const base64 = (bytes: ArrayBuffer): string => Buffer.from(bytes).toString("base64");
const buffer = (text: string): ArrayBuffer => new Uint8Array(Buffer.from(text, "base64")).buffer;

type Answer = Record<string, unknown>;

/** The Rust device process: one JSON command a line, answered in order. */
class Process {
  readonly #child: ChildProcessWithoutNullStreams;
  readonly #waiting: ((answer: Answer) => void)[] = [];

  constructor(path: string) {
    this.#child = spawn(path, [], { stdio: ["pipe", "pipe", "pipe"] });
    createInterface({ input: this.#child.stdout }).on("line", (line) => {
      this.#waiting.shift()?.(JSON.parse(line) as Answer);
    });
    this.#child.stderr.on("data", (data: Buffer) => process.stderr.write(data));
    // A device that dies answers every command it still owes, so no workload waits on it.
    this.#child.on("exit", (code) => {
      for (const waiting of this.#waiting.splice(0)) waiting({ error: `device exited ${code}` });
    });
  }

  ask(command: Answer): Promise<Answer> {
    return new Promise((resolve, reject) => {
      this.#waiting.push((answer) =>
        answer.error === undefined
          ? resolve(answer)
          : reject(new Error(`${String(command.op)}: ${JSON.stringify(answer.error)}`)),
      );
      this.#child.stdin.write(`${JSON.stringify(command)}\n`);
    });
  }

  close(): void {
    this.#child.stdin.end();
  }
}

interface Settled {
  readonly outcome: string;
  readonly seq: number;
  readonly error?: { readonly reason: string };
}

/** A held keystroke as authored: its record, and the arguments its push carries. */
interface Authored {
  readonly unsent: Unsent;
  readonly counter: number;
  /** The device's merged records pending when it authored this one. */
  readonly pending: readonly number[];
  readonly changes: number;
  readonly text: string;
  readonly args: Record<string, unknown>;
}

/** A keystroke the device holds unsent while its last batch is in flight (finding 47). */
interface Unsent {
  readonly field: string;
  readonly pos: number;
  readonly remove: number;
  readonly text: string;
  readonly handler: Handler;
  readonly arrived: number;
  readonly resolve: (settled: Settled) => void;
  readonly reject: (error: unknown) => void;
}

/** A field's capability: the seq it names, and the deployment's seal. */
interface Capability {
  readonly seq: number;
  readonly cap?: string;
}

/** One field a device holds: its seq, its length, its feed and who waits on it. */
class Held {
  seq = 0;
  len = 0;
  /** The newest capability a disclosure, feed or snapshot answer handed the device. */
  capability: Capability = { seq: 0 };
  stop: (() => void) | undefined;
  waiters: { seq: number; resolve: () => void }[] = [];

  constructor(readonly name: string) {}
}

/** One field as a kinds device holds it: its canonical state, its rows, and its own records pending. */
class Copy {
  canonical: State;
  seq = 0;
  readonly rows: Placed[] = [];
  pending: {
    readonly counter: number;
    readonly base: number;
    readonly clock: number;
    readonly edits: readonly Edit[];
    readonly fixes: readonly Fix[];
    readonly deps: readonly number[];
  }[] = [];
  readonly bases = new Map<number, State>();
  readonly refused = new Set<number>();
  /** Records that did not merge, which the device archives. */
  archived = 0;
  stop: (() => void) | undefined;
  capability: Capability = { seq: 0 };
  readonly #waiters: { counter: number; resolve: () => void }[] = [];

  constructor(
    readonly kind: Kind,
    readonly ref: string,
    readonly writer: Author,
  ) {
    this.canonical = new State(kind);
  }

  own(held: Copy["pending"][number]): Own {
    const { counter, base, clock, edits, fixes } = held;
    return { counter, base, clock, writer: this.writer, edits, fixes };
  }

  /** The pending records the view folds: all but those authored on a refused record's view. */
  live(): Copy["pending"] {
    const doomed = new Set(this.refused);
    return this.pending.filter((held) => {
      if (held.deps.some((dep) => doomed.has(dep))) {
        doomed.add(held.counter);
        return false;
      }
      return true;
    });
  }

  #chain(pending: Copy["pending"]): number | undefined {
    if (pending.length === 0) return undefined;
    let chain = Math.min(...pending.map((held) => held.base));
    for (let at = this.rows.length - 1; at >= 0; at--) {
      const row = this.rows[at]!;
      if (row.seq <= chain) break;
      if (row.own !== undefined) chain = Math.min(chain, row.own.base);
    }
    return chain;
  }

  /**
   * The root of `view` a record authored on it carries (§4.4): a plain text's, its pieces over
   * the canonical text, its canonical scalars by position and the rest by id; any other kind's,
   * its visible root.
   */
  root(view: State): Uint8Array {
    const canonical = new Pager().root(this.canonical);
    const kept = this.canonical.get([]);
    const shown = view.get([]);
    if (this.kind.kind !== "text" || kept?.kind !== "text" || shown?.kind !== "text")
      return new Pager().root(view);
    const index = new Map(kept.chars.map((char, at) => [char.id.key, at]));
    const pieces = new Pieces(kept.chars.length);
    let rank = 0;
    let next = 0;
    for (const char of shown.chars) {
      const at = index.get(char.id.key);
      if (at === undefined) pieces.insert(rank, char.id, char.ch);
      else {
        if (at > next) pieces.delete(rank, at - next);
        next = at + 1;
      }
      rank++;
    }
    if (next < kept.chars.length) pieces.delete(rank, kept.chars.length - next);
    return pieces.root(canonical);
  }

  view(): [State, Fix[]] {
    const live = this.live();
    const floor = this.#chain(live);
    if (floor === undefined) return [this.canonical.clone(), []];
    const start = this.bases.get(floor);
    if (start === undefined) throw new Error("kinds device: no pinned base");
    const lanes = new Lanes(start, this.writer);
    for (const row of this.rows) if (row.seq > floor && row.seq <= this.seq) lanes.row(row);
    const state = this.canonical.clone();
    const fixes: Fix[] = [];
    for (const held of live)
      lanes.integrate(
        state,
        this.own(held),
        VIEW + held.counter,
        true,
        { seq: undefined },
        [],
        fixes,
      );
    return [state, fixes];
  }

  /** Apply a canonical entry by visible rank, its ids checked, and check its root. */
  receive(entry: Entry): void {
    if (entry.seq !== this.seq + 1)
      throw new Error(`kinds device: entry ${entry.seq} after ${this.seq}`);
    entry.ops.forEach((canon, index) => this.canonical.apply(canon, [entry.seq, index]));
    if (Values.bytes(new Pager().root(this.canonical), entry.root) !== 0)
      throw new Error(`kinds device: entry ${entry.seq} reached another root`);
    let own: Own | undefined;
    if (entry.writer.hex === this.writer.hex) {
      const at = this.pending.findIndex((held) => held.counter === entry.counter);
      if (at < 0) throw new Error("kinds device: an own entry no record is pending for");
      const [held] = this.pending.splice(at, 1);
      own = this.own(held!);
    }
    this.rows.push({
      seq: entry.seq,
      writer: entry.writer,
      counter: entry.counter,
      headOf: entry.headOf,
      ops: entry.ops,
      own,
    });
    this.seq = entry.seq;
    this.#forget();
  }

  /** A settlement: a record that did not merge leaves the pending set, archived. */
  settle(counter: number, merged: boolean): void {
    if (merged) return;
    const at = this.pending.findIndex((held) => held.counter === counter);
    if (at >= 0) {
      this.pending.splice(at, 1);
      this.refused.add(counter);
      this.archived++;
    }
    this.#forget();
  }

  /** Resolves once `counter` no longer stands pending: its entry came, or it settled otherwise. */
  resolved(counter: number): Promise<void> {
    if (!this.pending.some((held) => held.counter === counter)) return Promise.resolve();
    return new Promise((resolve) => this.#waiters.push({ counter, resolve }));
  }

  #forget(): void {
    const floor = this.#chain(this.pending);
    if (floor === undefined) this.bases.clear();
    else for (const base of this.bases.keys()) if (base < floor) this.bases.delete(base);
    for (const waiter of this.#waiters.splice(0))
      if (this.pending.some((held) => held.counter === waiter.counter)) this.#waiters.push(waiter);
      else waiter.resolve();
  }
}

/**
 * A replica of every kind (`proto-kinds`): one counter and one clock across its fields, each
 * field a `Copy` of the deployment's; its records authored on its view and pushed in batches
 * through `embedded:push`, each record one `kinds:edit` of the bench app.
 */
class Kinded {
  counter = 0;
  clock = 0;
  readonly copies = new Map<string, Copy>();
  readonly writer: Author;
  #client: ConvexClient | undefined;
  readonly outcomes = new Map<string, number>();

  constructor(readonly replica: string) {
    this.writer = Author.replica(this.replicaId);
  }

  get replicaId(): string {
    return createHash("sha256").update(this.replica).digest("hex").slice(0, 32);
  }

  open(kinds: ReadonlyMap<string, Kind>, refs: ReadonlyMap<string, string>): Promise<void[]> {
    this.#client = new ConvexClient(url!);
    return Promise.all(
      [...refs].map(async ([field, ref]) => {
        const copy = new Copy(kinds.get(field)!, ref, this.writer);
        this.copies.set(field, copy);
        copy.capability = (await this.#client!.query(disclose, { field: ref })) as Capability;
        this.#follow(copy);
      }),
    );
  }

  #follow(copy: Copy): void {
    copy.stop?.();
    copy.stop = this.#client!.onUpdate(
      pull,
      {
        request: {
          kind: "feed",
          runtime,
          field: copy.ref,
          after: copy.seq,
          limit: FEED_PAGE,
          ...copy.capability,
        },
      },
      (answer) => {
        const page = answer as { entries: ArrayBuffer[]; capability: Capability };
        if (page.capability.seq > copy.capability.seq) copy.capability = page.capability;
        if (page.entries.length === 0) return;
        for (const bytes of page.entries) {
          const entry = decodeEntry(new Uint8Array(bytes));
          if (entry.seq <= copy.seq) continue;
          copy.receive(entry);
        }
        this.#follow(copy);
      },
    );
  }

  /** Author a record of `field` on the view, `run` its write: undefined when it writes nothing. */
  author(field: string, run: (value: Value) => Value): Rec | undefined {
    const copy = this.copies.get(field)!;
    const [view, fixes] = copy.view();
    const deps = copy.live().map((held) => held.counter);
    const edits = Diff.edits(view, run(view.render([])), this.writer, this.clock);
    if (edits.length === 0) return undefined;
    const record: Rec = {
      counter: this.counter++,
      clock: this.clock,
      fields: [
        {
          field: new TextEncoder().encode(copy.ref),
          base: copy.seq,
          view: copy.root(view),
          edits,
        },
      ],
    };
    this.clock += recordMinted(record);
    if (!copy.bases.has(copy.seq)) copy.bases.set(copy.seq, copy.canonical.clone());
    copy.pending.push({
      counter: record.counter,
      base: copy.seq,
      clock: record.clock,
      edits,
      fixes,
      deps,
    });
    return record;
  }

  /**
   * Push `batch` as one call, settling each record by its answer; the rest go in the next. A
   * record marked `oversize` goes as the stub a device sends for one past Convex's argument limit.
   */
  async push(
    rowId: string,
    batch: { record: Rec; field: string; args: Record<string, unknown>; oversize?: number }[],
  ): Promise<Settled[]> {
    const settled: Settled[] = [];
    let left = batch;
    let acked = -1;
    while (left.length > 0) {
      const bases = [...this.copies.values()].map((copy) => ({ ref: copy.ref, base: copy.seq }));
      const answers = (
        (await this.#client!.mutation(push, {
          request: {
            kind: "batch",
            deployment: url!,
            replicaId: this.replicaId,
            runtime,
            acked,
            pending: [],
            pins: [],
            records: left.map(({ record, args, oversize }) =>
              oversize !== undefined
                ? {
                    functionName: "kinds:edit",
                    args: {},
                    record: encodeRecord(record).slice().buffer,
                    logicalFingerprint: "",
                    mutationTime: 0,
                    randomSeed: "",
                    inserts: [],
                    schedules: [],
                    uploads: [],
                    revisionCheckpoints: [],
                    reads: [],
                    bases: [],
                    oversize,
                  }
                : {
                    functionName: "kinds:edit",
                    args,
                    record: encodeRecord(record).slice().buffer,
                    logicalFingerprint: "",
                    mutationTime: 0,
                    randomSeed: "",
                    inserts: [],
                    schedules: [],
                    uploads: [],
                    revisionCheckpoints: [],
                    reads: [{ table: "kinds", rowId }],
                    bases: bases.map((held) => {
                      const write = record.fields.find(
                        (field) => new TextDecoder().decode(field.field) === held.ref,
                      );
                      return write === undefined ? held : { ref: held.ref, base: write.base };
                    }),
                  },
            ),
          },
        })) as { answers: Settled[] }
      ).answers;
      settled.push(...answers);
      for (const [at, answer] of answers.entries()) {
        const { record, field } = left[at]!;
        this.outcomes.set(answer.outcome, (this.outcomes.get(answer.outcome) ?? 0) + 1);
        acked = Math.max(acked, record.counter);
        const copy = this.copies.get(field)!;
        copy.settle(record.counter, answer.outcome === "merge");
        await copy.resolved(record.counter);
      }
      left = left.slice(answers.length);
    }
    return settled;
  }

  /**
   * Push a stub of a record past Convex's argument limit, then a record after it: the stub is
   * refused `limitExceeded` with Convex's text and spends its counter, and the record behind it
   * runs.
   */
  async oversize(
    rowId: string,
    field: string,
    args: Record<string, unknown>,
    run: (value: Value) => Value,
  ): Promise<void> {
    const stub: Rec = { counter: this.counter++, clock: this.clock, fields: [] };
    const next = this.author(field, run);
    const answers = await this.push(rowId, [
      { record: stub, field, args, oversize: 17 * 2 ** 20 },
      ...(next === undefined ? [] : [{ record: next, field, args }]),
    ]);
    const [refused, after] = answers;
    const text = "Arguments for embedded:push are too large (actual: 17 MiB, limit: 16 MiB)";
    if (refused?.outcome !== "limitExceeded" || refused.error?.reason !== text)
      throw new Error(`kinds replica: an oversized record answered ${JSON.stringify(refused)}`);
    if (next !== undefined && (after === undefined || after.outcome === "limitExceeded"))
      throw new Error(
        `kinds replica: the record after an oversized one answered ${JSON.stringify(after)}`,
      );
  }

  async close(): Promise<void> {
    for (const copy of this.copies.values()) copy.stop?.();
    await this.#client?.close();
  }
}

/** A device online: its process, its Convex client, and a feed subscription per field it holds. */
class Device {
  readonly outcomes = new Map<string, number>();
  /** Sockets the deployment closed, and of them those an exhausted OCC retry closed. */
  closes = 0;
  conflicts = 0;
  /**
   * Each refused record's after-image as the device rendered it when it wrote, by field; none for
   * a record a snapshot re-authored while it was in flight (§2.7), whose archived image is of the
   * write as re-authored.
   */
  readonly images = new Map<string, (string | undefined)[]>();
  /** When each record's keystroke arrived, until its own entry reaches the device. */
  readonly #born = new Map<number, number>();
  /**
   * Records sent and not yet back: a merged one until the feed brings its entry, any other until
   * its push answers. While any is, keystrokes wait in `#unsent` (author on send, finding 47).
   */
  readonly #flying = new Set<number>();
  readonly #unsent: Unsent[] = [];
  #sending = false;
  #installing = false;
  readonly #drained: (() => void)[] = [];
  /** The newest counter whose push answered: the receipts through it retire. */
  #acked = -1;
  /** Refused records a snapshot had re-authored before they settled (§2.7). */
  reauthored = 0;
  snapshots = 0;
  /**
   * How long the device took to open: its process, its store and the last field it holds, whose
   * text it reads from the store.
   */
  opened = 0;
  /** Snapshot answer pages read. */
  reads = 0;
  /** Records pending when a snapshot opened, and of them those it held (`open` by counters). */
  pendingAtOpen = 0;
  heldAtOpen = 0;
  /** Batches sent, the calls they took (more than one when a call split), and from each record's send until its push answered. */
  batches = 0;
  calls = 0;
  readonly sent: number[] = [];
  /** The writer as the device's answers name it (base64). */
  #key = "";
  #process: Process | undefined;
  #client: ConvexClient | undefined;
  #applying = Promise.resolve();
  readonly #fields = new Map<string, Held>();
  /** The counters whose push answered, and what waits for one to be answered. */
  readonly #answered = new Set<number>();
  readonly #unanswered = new Map<number, (() => void)[]>();

  constructor(
    readonly dir: string,
    readonly replica: string,
    readonly wire: Wire,
  ) {}

  /** The replica id the product names it by: 32 lowercase hex digits of its name's digest. */
  get replicaId(): string {
    return createHash("sha256").update(this.replica).digest("hex").slice(0, 32);
  }

  get #device(): Process {
    if (this.#process === undefined) throw new Error("proto device: not open");
    return this.#process;
  }

  holds(field: string): boolean {
    return this.#fields.has(field);
  }

  /** The field's length as its typist sees it: the view, with the keystrokes not yet sent. */
  len(field: string): number {
    let len = this.#fields.get(field)?.len ?? 0;
    for (const unsent of this.#unsent)
      if (unsent.field === field) len += Array.from(unsent.text).length - unsent.remove;
    return Math.max(0, len);
  }

  /** Whether any record this device sent is still in flight. */
  get flying(): boolean {
    return this.#flying.size > 0;
  }

  async open(fields: readonly string[]): Promise<void> {
    await mkdir(this.dir, { recursive: true });
    const opening = performance.now();
    this.#process = new Process(binary!);
    const opened = await this.#device.ask({
      op: "open",
      dir: this.dir,
      deployment: url,
      replica: this.replicaId,
    });
    this.#key = String(opened.writer);
    this.#client = new ConvexClient(url!, {
      webSocketConstructor: this.wire.socket((event) => this.#closed(event)),
    });
    for (const name of fields) {
      const held = this.#fields.get(name) ?? new Held(name);
      this.#fields.set(name, held);
      const holds = await this.#device.ask({ op: "seq", field: name });
      held.seq = Number(holds.seq);
      held.len = Number(holds.len);
      // The page that holds the field discloses it, as the product's page answer would.
      held.capability = (await this.#client!.query(disclose, { field: name })) as Capability;
      this.opened = performance.now() - opening;
      // A seeded field's seq is 0 until its first entry, so a device holds it once it has text.
      if (held.seq === 0 && held.len === 0 && scale > 0) await this.install(name);
      else this.#subscribe(held);
    }
  }

  /**
   * The client schedules its reconnect after this listener runs, with a backoff of a second and
   * more for a close it does not classify; an OCC close is no fault of the connection, so the
   * reconnect it scheduled is replaced by one now.
   */
  #closed(event: CloseEvent): void {
    if (event.code === 1000) return;
    this.closes += 1;
    if (!event.reason.includes("OptimisticConcurrencyControl")) return;
    this.conflicts += 1;
    const client = this.#client;
    setTimeout(() => {
      if (client === undefined || client.closed) return;
      const manager: unknown = Reflect.get(client.client, "webSocketManager");
      if (typeof manager !== "object" || manager === null) return;
      const reconnect: unknown = Reflect.get(manager, "tryReconnectImmediately");
      if (typeof reconnect === "function") Reflect.apply(reconnect, manager, []);
    }, 0);
  }

  #subscribe(held: Held): void {
    held.stop?.();
    held.stop = this.#client!.onUpdate(
      pull,
      {
        request: {
          kind: "feed",
          runtime,
          field: held.name,
          after: held.seq,
          limit: FEED_PAGE,
          ...held.capability,
        },
      },
      (answer) => {
        const page = answer as { entries: ArrayBuffer[]; seq: number; capability: Capability };
        if (page.capability.seq > held.capability.seq) held.capability = page.capability;
        if (page.entries.length === 0) return;
        this.#applying = this.#applying.then(() => this.#answer(held, page.entries));
      },
    );
  }

  async #answer(held: Held, entries: ArrayBuffer[]): Promise<void> {
    const answered = await this.#device.ask({
      op: "answer",
      field: held.name,
      entries: entries.map(base64),
    });
    if (answered.ok === true) {
      const now = performance.now();
      for (const [writer, counter] of answered.applied as [string, number][]) {
        if (writer === this.#key) continue;
        const at = arrivals.get(`${writer}:${counter}`);
        if (at !== undefined) visible.push(now - at);
      }
      this.#own(answered.own as number[]);
      const seq = Number(answered.seq);
      if (seq > held.seq) {
        held.seq = seq;
        this.#subscribe(held);
      }
    } else if (answered.gap === true) {
      await this.install(held.name);
    } else if (typeof answered.wait === "number") {
      // An entry names a record of this replica its push has not answered: the device applies
      // the page once the answer says whether the entry is that record.
      await this.#settled(answered.wait);
      return await this.#answer(held, entries);
    } else {
      throw new Error(`proto device ${this.replica}: ${String(answered.error)}`);
    }
    held.waiters = held.waiters.filter((waiter) => {
      if (held.seq < waiter.seq) return true;
      waiter.resolve();
      return false;
    });
  }

  /**
   * Install the head's visible state from a held snapshot, read an answer page at a time, then
   * close the hold and follow the feed from its seq.
   */
  async install(field: string): Promise<void> {
    this.#installing = true;
    try {
      await this.#install(field);
    } finally {
      this.#installing = false;
      this.#flush();
    }
  }

  /**
   * Install the head again while records are in flight, in turn with the feed's answers, as a
   * device that fell behind the log's floor would (§2.7).
   */
  reinstall(field: string): Promise<void> {
    const next = this.#applying.then(() => this.install(field));
    this.#applying = next;
    return next;
  }

  async #install(field: string): Promise<void> {
    const held = this.#fields.get(field)!;
    // Every pending record's push was sent before the open, on the same socket, so the open answers
    // each one as placed or not.
    const pending = (await this.#device.ask({ op: "pending", field })).pending as number[];
    // A device that fell behind the log's floor holds a stale capability: its page discloses the
    // field again before it opens.
    held.capability = (await this.#client!.query(disclose, { field })) as Capability;
    const opened = (await this.#client!.mutation(push, {
      request: {
        kind: "open",
        deployment: url!,
        replicaId: this.replicaId,
        runtime,
        field,
        pending,
        ...held.capability,
      },
    })) as {
      hold: string;
      seq: number;
      root: ArrayBuffer;
      held: number[];
      capability: Capability;
    };
    const cap = opened.capability.cap;
    // Each answer page is staged as it arrives, in a transaction of its own (§4.1); the last
    // carries the root, which the device checks before it switches to the snapshot.
    let installed: Answer = {};
    for (let after = 0, done = false; !done;) {
      const page = (await this.#client!.query(pull, {
        request: { kind: "snapshot", runtime, hold: opened.hold, after, cap },
      })) as {
        pages: ArrayBuffer[];
        next: number;
        done: boolean;
      };
      after = page.next;
      done = page.done;
      this.reads += 1;
      installed = await this.#device.ask({
        op: "stage",
        field,
        seq: opened.seq,
        pages: page.pages.map(base64),
        ...(done ? { root: base64(opened.root), held: opened.held } : {}),
      });
    }
    await this.#client!.mutation(push, {
      request: { kind: "close", runtime, hold: opened.hold, cap },
    });
    this.#own(installed.own as number[]);
    this.snapshots += 1;
    this.pendingAtOpen += pending.length;
    this.heldAtOpen += opened.held.length;
    held.seq = opened.seq;
    held.capability = opened.capability;
    held.len = Number(installed.len);
    this.#subscribe(held);
  }

  /** Records whose own entries reached the device: their canonical latency ends. */
  #own(counters: readonly number[]): void {
    const now = performance.now();
    for (const counter of counters) {
      const born = this.#born.get(counter);
      if (born !== undefined) canonical.push(now - born);
      this.#born.delete(counter);
      this.#flying.delete(counter);
    }
    if (this.#born.size === 0 && this.#unsent.length === 0)
      for (const resolve of this.#drained.splice(0)) resolve();
    this.#flush();
  }

  /**
   * Resolves once every merged record this device wrote is canonical on it: a queued record's
   * push answers before the sequencer places it, so the head's seq at that moment is no target.
   */
  drained(): Promise<void> {
    if (this.#born.size === 0 && this.#unsent.length === 0) return Promise.resolve();
    return new Promise((resolve) => this.#drained.push(resolve));
  }

  /** Resolves once the feed has brought `field` to `seq`. */
  reach(field: string, seq: number): Promise<void> {
    const held = this.#fields.get(field)!;
    if (held.seq >= seq) return Promise.resolve();
    return new Promise((resolve) => held.waiters.push({ seq, resolve }));
  }

  /**
   * The handler's keystroke: held until nothing this device sent is in flight, then authored on
   * the view at that moment with every keystroke held beside it, each pushed through its `handler`
   * and settled by the deployment's answer (author on send, finding 47).
   */
  type(
    field: string,
    pos: number,
    remove: number,
    text: string,
    handler: Handler = "type",
    arrived = performance.now(),
  ): Promise<Settled> {
    return new Promise((resolve, reject) => {
      this.#unsent.push({ field, pos, remove, text, handler, arrived, resolve, reject });
      this.#flush();
    });
  }

  /**
   * Send every held keystroke as one batch once nothing is in flight: each authored in turn, then
   * all of them in one push call, whose handler runs each record in a subtransaction of its own. A
   * call that reaches the end of its transaction's budget answers the records it ran, and the rest
   * go in the next call.
   */
  #flush(): void {
    if (this.#sending || this.#installing || this.#flying.size > 0 || this.#unsent.length === 0)
      return;
    this.#sending = true;
    const batch = this.#unsent.splice(0);
    this.batches += 1;
    void (async () => {
      let authored: Authored[] = [];
      try {
        for (const unsent of batch) authored.push(await this.#author(unsent));
      } catch (error) {
        for (const unsent of batch) unsent.reject(error);
        return;
      } finally {
        this.#sending = false;
      }
      try {
        while (authored.length > 0) {
          this.calls += 1;
          const sent = performance.now();
          const settled = (
            (await this.#client!.mutation(workload === "proto-split" ? pushUnder : push, {
              request: {
                kind: "batch",
                deployment: url!,
                replicaId: this.replicaId,
                runtime,
                acked: this.#acked,
                // A record's device-named pending holds the batch's own before it: the batch
                // names its first record's.
                pending: authored[0]?.pending ?? [],
                pins: [],
                records: authored.map((record) => record.args),
              },
              ...(workload === "proto-split" ? { documentsRead: UNDER } : {}),
            })) as { answers: Settled[] }
          ).answers;
          const at = performance.now() - sent;
          for (const [index, answer] of settled.entries()) {
            const record = authored[index]!;
            this.sent.push(at);
            record.unsent.resolve(await this.#settle(record, answer));
          }
          authored = authored.slice(settled.length);
        }
      } catch (error) {
        for (const record of authored) record.unsent.reject(error);
      }
      this.#flush();
    })();
  }

  /** Author `unsent` on the view now: the record and the push arguments it travels with. */
  async #author(unsent: Unsent): Promise<Authored> {
    const { field, remove, text, handler, arrived } = unsent;
    const held = this.#fields.get(field)!;
    const pos = Math.min(unsent.pos, held.len);
    // The after-image an archive must match, read where the workload can refuse a record.
    const image =
      workload === "proto-head" ||
      workload === "proto-converge" ||
      workload === "proto-refuse" ||
      typists !== undefined;
    const authored = await this.#device.ask({
      op: "edit",
      field,
      pos,
      remove: Math.min(remove, held.len - pos),
      text,
      image,
    });
    const counter = Number(authored.counter);
    this.#born.set(counter, arrived);
    arrivals.set(`${this.#key}:${counter}`, arrived);
    this.#flying.add(counter);
    held.len = Number(authored.len);
    return {
      unsent,
      counter,
      pending: authored.pending as number[],
      changes: Number(authored.changes),
      text: String(authored.text),
      args: {
        functionName: `keystrokes:${handler}`,
        args: { id: rows.get(field), pos, remove, text },
        record: buffer(String(authored.record)),
        logicalFingerprint: "",
        mutationTime: 0,
        randomSeed: "",
        inserts: [],
        schedules: [],
        uploads: [],
        revisionCheckpoints: [],
        reads: [{ table: "proto", rowId: rows.get(field) }],
        bases: [{ ref: field, base: Number(authored.base) }],
      },
    };
  }

  /** Resolves once the push of record `counter` has been answered. */
  #settled(counter: number): Promise<void> {
    if (this.#answered.has(counter)) return Promise.resolve();
    return new Promise((resolve) =>
      this.#unanswered.set(counter, [...(this.#unanswered.get(counter) ?? []), resolve]),
    );
  }

  /** Settle a record by its push's answer, in the order the records were authored. */
  async #settle(record: Authored, settled: Settled): Promise<Settled> {
    const { counter, unsent } = record;
    const { field } = unsent;
    const held = this.#fields.get(field)!;
    this.#acked = Math.max(this.#acked, counter);
    this.outcomes.set(settled.outcome, (this.outcomes.get(settled.outcome) ?? 0) + 1);
    // Only a merge makes the record canonical: Head, a run that wrote nothing (`none`) and a
    // refused run (`rejected`) leave the run's write standing, and a record that changed something
    // is archived. A record whose write changed nothing on the device authored nothing to archive.
    const merged = settled.outcome === "merge";
    const answered = await this.#device.ask({
      op: "settle",
      field,
      counter,
      outcome: settled.outcome,
    });
    // The device archives a refused record as it renders it at settlement, which for a record a
    // snapshot re-authored meanwhile is the write as re-authored, not as first shown.
    const reauthored = answered.reauthored === true;
    if (reauthored) this.reauthored += 1;
    if (!merged && record.changes > 0)
      this.images.set(field, [
        ...(this.images.get(field) ?? []),
        reauthored ? undefined : record.text,
      ]);
    held.len = Number(answered.len);
    this.#answered.add(counter);
    for (const resolve of this.#unanswered.get(counter) ?? []) resolve();
    this.#unanswered.delete(counter);
    if (!merged) {
      this.#born.delete(counter);
      this.#flying.delete(counter);
      this.#own([]);
    }
    return settled;
  }

  state(field: string): Promise<Answer> {
    return this.#device.ask({ op: "state", field });
  }

  async close(): Promise<void> {
    await this.#applying;
    for (const held of this.#fields.values()) held.stop?.();
    await this.#client?.close();
    this.#process?.close();
    this.#process = undefined;
  }
}

/**
 * A hang guard: a workload that stalls past `EMBEDDED_BENCH_GUARD_MS` (default 20 minutes) fails
 * loudly, naming the stage it stalled in, instead of waiting forever. It decides no outcome.
 */
const stage = { at: "start" };
const guard = setTimeout(
  () => {
    console.error(`bench stalled past its guard at: ${stage.at}`);
    process.exit(2);
  },
  Number(process.env.EMBEDDED_BENCH_GUARD_MS ?? 1_200_000),
);

const id = crypto.randomUUID().slice(0, 8);
const root = join(stores, `proto-${id}`);
const admin = new ConvexClient(url);
const name = (suffix: string) => `proto-${workload}-${id}-${suffix}`;
const head = async (field: string) =>
  (await admin.query(stats, { field })) as { seq: number; root: ArrayBuffer };

/** A field seeded with `scale` characters: its `fieldRef`, which its devices name it by. */
async function field(suffix: string): Promise<string> {
  const id = (await admin.mutation(create, { field: name(suffix) })) as string;
  const ref = Lineage.ref("proto", id, "body");
  rows.set(ref, id);
  for (let at = 0; at < scale; at += SEED_BATCH)
    await admin.mutation(seed, { field: ref, chars: Math.min(SEED_BATCH, scale - at), run });
  return ref;
}

const wire = new Wire();
const latencies: number[] = [];
const canonical: number[] = [];
/** When each record's keystroke arrived, by `writer:counter`, and keystroke → applied on another device. */
const arrivals = new Map<string, number>();
const quantiles = (values: readonly number[]) => {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
  return { p50: at(0.5), p90: at(0.9), p99: at(0.99) };
};
const visible: number[] = [];
const extra: Record<string, unknown> = {};
let started = 0;
let expected = operations;
const begin = () => {
  wire.clear();
  started = performance.now();
};
const epoch = (at: number) => (performance.timeOrigin + at) / 1000;
const devices: Device[] = [];
const checks: Answer[] = [];
/** The outcomes `proto-kinds`'s replicas counted, which hold no proto device. */
const kindsOutcomes: Record<string, number> = {};
const fields: string[] = [];
let random = 7;
const pick = (bound: number) => {
  random = (random * 1103515245 + 12345) % 2147483648;
  return bound <= 0 ? 0 : random % (bound + 1);
};

if (workload === "proto-keystrokes") {
  const x = await field("x");
  fields.push(x);
  const device = new Device(join(root, "a"), `a-${id}`, wire);
  devices.push(device);
  await device.open([x]);
  begin();
  for (let at = 0; at < operations; at += 1) {
    stage.at = `keystroke ${at}`;
    const sent = performance.now();
    await device.type(x, device.len(x), 0, "d");
    latencies.push(performance.now() - sent);
  }
  await device.drained();
  await device.reach(x, (await head(x)).seq);
} else if (workload === "proto-catch-up") {
  const x = await field("x");
  fields.push(x);
  const writer = new Device(join(root, "a"), `a-${id}`, new Wire());
  const reader = new Device(join(root, "b"), `b-${id}`, wire);
  devices.push(writer, reader);
  await writer.open([x]);
  await reader.open([x]);
  await reader.close();
  for (let at = 0; at < operations; at += 1) await writer.type(x, writer.len(x), 0, "d");
  await Promise.all(devices.map((device) => device.drained()));
  const target = (await head(x)).seq;
  begin();
  await reader.open([x]);
  extra.reopenMs = reader.opened;
  await reader.reach(x, target);
  const caught = performance.now();
  const fresh = new Device(join(root, "c"), `c-${id}`, new Wire());
  devices.push(fresh);
  const installing = performance.now();
  await fresh.open([x]);
  if (fresh.snapshots === 0) await fresh.install(x);
  await fresh.reach(x, target);
  extra.snapshotMs = performance.now() - installing;
  extra.snapshotReads = fresh.reads;
  extra.feedMs = caught - started;
} else if (workload === "proto-converge" || workload === "proto-head") {
  const x = await field("x");
  fields.push(x);
  const names = workload === "proto-converge" ? ["a", "b", "c"] : ["a", "b"];
  for (const device of names) {
    const opened = new Device(join(root, device), `${device}-${id}`, wire);
    devices.push(opened);
    await opened.open([x]);
  }
  begin();
  await Promise.all(
    devices.map(async (device, index) => {
      for (let at = 0; at < operations; at += 1) {
        const pos = pick(device.len(x));
        const handler: Handler =
          workload === "proto-head" && index === 0 && at % 4 === 3 ? "shout" : "type";
        // A shouted keystroke only types: one that also deletes can coincide with another
        // device's delete of the same character, settle `none`, and miss its intended Head.
        const remove = handler === "type" && at % 7 === 6 && pos < device.len(x) ? 1 : 0;
        await device.type(x, pos, remove, "abc"[index] ?? "x", handler);
      }
    }),
  );
  await Promise.all(devices.map((device) => device.drained()));
  const target = (await head(x)).seq;
  await Promise.all(devices.map((device) => device.reach(x, target)));
  expected = operations * devices.length;
} else if (workload === "proto-floor") {
  const writer = new ConvexClient(url, { webSocketConstructor: wire.socket(() => undefined) });
  const reader = new ConvexClient(url);
  const timed = async (call: () => Promise<unknown>) => {
    const samples: number[] = [];
    for (let at = 0; at < operations; at += 1) {
      const sent = performance.now();
      await call();
      samples.push(performance.now() - sent);
    }
    return quantiles(samples);
  };
  await writer.mutation(floorEmpty, {});
  begin();
  extra.empty = await timed(() => writer.mutation(floorEmpty, {}));
  extra.nested1 = await timed(() => writer.mutation(floorNested, { depth: 1 }));
  extra.nested3 = await timed(() => writer.mutation(floorNested, { depth: 3 }));
  const shown = new Map<number, () => void>();
  reader.onUpdate(floorLatest, {}, (n) => shown.get(n as number)?.());
  const written: number[] = [];
  const delivered: number[] = [];
  for (let at = 1; at <= operations; at += 1) {
    stage.at = `floor write ${at}`;
    const sent = performance.now();
    const seen = new Promise<void>((resolve) => shown.set(at, resolve));
    await writer.mutation(floorWrite, { n: at });
    written.push(performance.now() - sent);
    await seen;
    delivered.push(performance.now() - sent);
  }
  extra.write = quantiles(written);
  extra.delivered = quantiles(delivered);
  await writer.close();
  await reader.close();
  expected = operations * 4;
} else if (typists !== undefined) {
  const count = Number(spread?.[2] ?? 1);
  for (let at = 0; at < count; at += 1) fields.push(await field(count === 1 ? "x" : `x${at}`));
  for (let at = 0; at < Number(typists); at += 1) {
    const opened = new Device(join(root, `t${at}`), `t${at}-${id}`, wire);
    devices.push(opened);
    await opened.open([fields[at % count]!]);
  }
  const uniform = () => pick(999_999) / 1_000_000;
  const bursts = workload === "proto-refuse" || workload === "proto-split";
  begin();
  await Promise.all(
    devices.map(async (device, index) => {
      const x = fields[index % count]!;
      const rate = 5 + pick(300) / 100;
      const text = "abcdefghijklmnopqrstuvwxyz"[index % 26] ?? "x";
      let cursor = pick(device.len(x));
      let due = performance.now();
      const typed: Promise<void>[] = [];
      for (let at = 0; at < operations; at += 1) {
        stage.at = `typist ${index} keystroke ${at}`;
        // `proto-refuse` and `proto-split` type in bursts of five at once, so batches hold several.
        if (!bursts || at % 5 === 0) {
          due += ((bursts ? 5 : 1) * (-Math.log(1 - uniform()) * 1000)) / rate;
          await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - performance.now())));
        }
        const len = device.len(x);
        if (pick(19) === 0) cursor = pick(len);
        cursor = Math.min(cursor, len);
        const back = cursor > 0 && pick(9) === 0;
        const arrived = performance.now();
        if (workload === "proto-install" && index === 0 && at % 25 === 24 && device.flying)
          typed.push(device.reinstall(x));
        typed.push(
          device
            .type(
              x,
              back ? cursor - 1 : cursor,
              back ? 1 : 0,
              back ? "" : text,
              workload === "proto-refuse" && index === 0 && at % 5 === 4 ? "fail" : "type",
              arrived,
            )
            .then(() => {
              latencies.push(performance.now() - arrived);
            }),
        );
        cursor += back ? -1 : 1;
      }
      await Promise.all(typed);
    }),
  );
  const typed = performance.now();
  await Promise.all(devices.map((device) => device.drained()));
  for (const x of fields) {
    const target = (await head(x)).seq;
    await Promise.all(
      devices.filter((device) => device.holds(x)).map((device) => device.reach(x, target)),
    );
  }
  extra.convergeMs = performance.now() - typed;
  expected = operations * devices.length;
} else if (workload === "proto-kinds") {
  // Every kind but plain text under the sequenced push: three replicas apply the kinds harness's
  // edit mix (`walker/apps.ts`) to one row of the bench app's `kinds` table, each edit a
  // `kinds:edit` record, every seventh of the first replica's diverging from what it sends (Head).
  const tag = `kinds-${id}`;
  const notes = (await admin.mutation(notesSeed, { run: tag, count: 6 })) as string[];
  await admin.mutation(kindsSeed, { run: tag });
  const row = (await admin.query(kindsGet, { run: tag })) as Record<string, Value> & {
    _id: string;
  };
  const table = schema.analysis.storeSchema.tables.find((held) => held.name === "kinds");
  const kinds = new Map(
    (table?.mergeFields ?? []).map(
      (definition) => [definition.field, Kinds.of(definition)] as const,
    ),
  );
  const refs = new Map(
    [...kinds.keys()].map((field) => [field, Lineage.ref("kinds", row._id, field)]),
  );
  fields.push(...refs.values());
  const replicas = ["a", "b", "c"].map((name) => new Kinded(`${name}-${id}`));
  await Promise.all(replicas.map((replica) => replica.open(kinds, refs)));
  const MIX = [
    "text",
    "rich",
    "count",
    "set",
    "map",
    "doc",
    "list",
    "tree",
    "cell",
    "ids",
  ] as const;
  let hosted = 0;
  const where = (kind: string) =>
    ["list", "tree", "cell", "ids"].includes(kind)
      ? { field: "nested", key: kind }
      : { field: kind === "doc" ? "page" : kind, key: undefined };
  const apply = (kind: string, key: string | undefined, value: Value, params: Params): Value => {
    if (key === undefined) return Apps.mutate(kind, value, params);
    const held = Values.get(value, key) ?? (key === "cell" ? null : []);
    if (kind !== "ids") return { ...Values.object(value), [key]: Apps.mutate(kind, held, params) };
    const named = Values.items(held).map((note) => `b${notes.indexOf(String(note))}`);
    const next = Values.items(Apps.mutate(kind, named, params));
    return {
      ...Values.object(value),
      [key]: next.map((name) => notes[Number(String(name).slice(1))]!),
    };
  };
  begin();
  await Promise.all(
    replicas.map(async (replica, index) => {
      for (let at = 0; at < operations;) {
        stage.at = `kinds replica ${index} edit ${at}`;
        const batch: { record: Rec; field: string; args: Record<string, unknown> }[] = [];
        for (let size = 1 + pick(2); size > 0 && at < operations; size--, at++) {
          const kind = MIX[Math.floor((pick(999_999) / 1_000_000) * MIX.length)]!;
          const params: Params = [pick(999), pick(999), pick(999), pick(999)];
          const { field, key } = where(kind);
          const diverge = index === 0 && at % 7 === 6;
          const local: Params = diverge
            ? [params[0], params[1] + 1, params[2] + 1, params[3]]
            : params;
          const record = replica.author(field, (value) => apply(kind, key, value, local));
          if (record !== undefined)
            batch.push({ record, field, args: { run: tag, kind, params: [...params] } });
        }
        if (batch.length > 0) await replica.push(row._id, batch);
        // The deployment edits too, through the same mutation run by no device: a hosted
        // writer's record of the field, which every replica's feed brings like another writer's.
        if (index === 0 && pick(4) === 0) {
          const kind = MIX[Math.floor((pick(999_999) / 1_000_000) * MIX.length)]!;
          const params: Params = [pick(999), pick(999), pick(999), pick(999)];
          await admin.mutation(kindsEdit, { run: tag, kind, params });
          hosted++;
        }
      }
    }),
  );
  const counted: Params = [pick(999), pick(999), pick(999), pick(999)];
  await replicas[0]!.oversize(
    row._id,
    where("count").field,
    { run: tag, kind: "count", params: [...counted] },
    (value) => apply("count", undefined, value, counted),
  );
  for (const [field, ref] of refs) {
    const target = (await head(ref)).seq;
    await Promise.all(
      replicas.map(
        (replica) =>
          new Promise<void>((resolve) => {
            const copy = replica.copies.get(field)!;
            const wait = () => (copy.seq >= target ? resolve() : setTimeout(wait, 20));
            wait();
          }),
      ),
    );
  }
  const deployed = (await admin.query(kindsGet, { run: tag })) as Record<string, Value>;
  /** A value as JSON with every object's keys in order, so two renders compare by content. */
  const canonical = (value: Value | undefined): string =>
    JSON.stringify(value ?? null, (_, held: unknown) =>
      typeof held === "object" && held !== null && !Array.isArray(held)
        ? Object.fromEntries(Object.entries(held).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
        : held,
    );
  // A replica that never held a field installs it from a snapshot: the canonical ops that build its
  // visible state from an empty field, paged, whose root must be the head's.
  const fresh = new ConvexClient(url!);
  const freshId = createHash("sha256").update(`d-${id}`).digest("hex").slice(0, 32);
  const installed = new Map<string, boolean>();
  for (const [field, ref] of refs) {
    const kind = kinds.get(field)!;
    if (kind.kind === "text") continue;
    const capability = (await fresh.query(disclose, { field: ref })) as Capability;
    const opened = (await fresh.mutation(push, {
      request: {
        kind: "open",
        deployment: url!,
        replicaId: freshId,
        runtime,
        field: ref,
        pending: [],
        ...capability,
      },
    })) as { hold: string; seq: number; root: ArrayBuffer; capability: Capability };
    const state = new State(kind);
    for (let after = 0, done = false; !done;) {
      const page = (await fresh.query(pull, {
        request: {
          kind: "snapshot",
          runtime,
          hold: opened.hold,
          after,
          cap: opened.capability.cap,
        },
      })) as { pages: ArrayBuffer[]; next: number; done: boolean };
      for (const bytes of page.pages)
        decodeEntry(new Uint8Array(bytes)).ops.forEach((canon, at) =>
          state.apply(canon, [opened.seq, after + at]),
        );
      after = page.next;
      done = page.done;
    }
    await fresh.mutation(push, {
      request: { kind: "close", runtime, hold: opened.hold, cap: opened.capability.cap },
    });
    installed.set(
      field,
      Values.bytes(new Pager().root(state), new Uint8Array(opened.root)) === 0 &&
        canonical(state.render([])) === canonical(deployed[field]),
    );
  }
  await fresh.close();
  for (const [field, ref] of refs) {
    const root = Buffer.from((await head(ref)).root).toString("base64");
    for (const replica of replicas) {
      const copy = replica.copies.get(field)!;
      const [view] = copy.view();
      const shown = canonical(copy.canonical.render([]));
      checks.push({
        device: replica.replica,
        field,
        seq: copy.seq,
        rootMatches: Buffer.from(new Pager().root(copy.canonical)).toString("base64") === root,
        viewMatchesCanonical: canonical(view.render([])) === shown,
        valueMatches: canonical(deployed[field]) === shown,
        installed: installed.get(field) ?? true,
        pending: copy.pending.length,
        archived: copy.archived,
        archiveMatches: true,
      });
    }
  }
  for (const replica of replicas) {
    for (const [outcome, count] of replica.outcomes)
      kindsOutcomes[outcome] = (kindsOutcomes[outcome] ?? 0) + count;
    await replica.close();
  }
  expected = operations * replicas.length;
  extra.hosted = hosted;
} else if (workload === "proto-fields") {
  const x = await field("x");
  const y = await field("y");
  fields.push(x, y);
  const a = new Device(join(root, "a"), `a-${id}`, wire);
  const b = new Device(join(root, "b"), `b-${id}`, wire);
  devices.push(a, b);
  await a.open([x, y]);
  await b.open([x]);
  begin();
  await Promise.all([
    (async () => {
      for (let at = 0; at < operations; at += 1) {
        const into = at % 2 === 0 ? x : y;
        await a.type(into, pick(a.len(into)), 0, "a");
      }
    })(),
    (async () => {
      for (let at = 0; at < operations; at += 1) await b.type(x, pick(b.len(x)), 0, "b");
    })(),
  ]);
  await Promise.all(devices.map((device) => device.drained()));
  for (const into of [x, y]) {
    const target = (await head(into)).seq;
    await a.reach(into, target);
    if (into === x) await b.reach(into, target);
  }
  expected = operations * 2;
} else {
  throw new Error(
    `unknown proto workload ${workload}; one of proto-keystrokes, proto-catch-up, proto-converge, proto-head, proto-fields, proto-typists-N`,
  );
}
const ended = performance.now();
const ms = ended - started;

for (const into of fields) {
  const deployed = Buffer.from((await head(into)).root).toString("base64");
  for (const device of devices) {
    if (!device.holds(into)) continue;
    const state = await device.state(into);
    const images = device.images.get(into) ?? [];
    const archive = (state.archive as string[] | undefined) ?? [];
    checks.push({
      device: device.replica,
      field: into.slice(-1),
      seq: state.seq,
      rootMatches: state.root === deployed,
      viewMatchesCanonical: state.text === state.canonical,
      pending: state.pending,
      divergences: state.divergences,
      archived: archive.length,
      archiveMatches:
        archive.length === images.length &&
        archive.every((text, at) => images[at] === undefined || text === images[at]),
      ...(archive.length === images.length &&
      archive.every((text, at) => images[at] === undefined || text === images[at])
        ? {}
        : {
            mismatch: {
              archived: archive.length,
              expected: images.length,
              at: archive.findIndex((text, at) => images[at] !== undefined && text !== images[at]),
              sample: archive
                .map((text, at) => [text, images[at]])
                .find(([text, image]) => image !== undefined && text !== image),
              all: archive.flatMap((text, at) => {
                const image = images[at];
                if (image === undefined || image === text) return [];
                let first = 0;
                while (first < text.length && text[first] === image[first]) first++;
                return [
                  {
                    at,
                    archived: text.slice(first, first + 12),
                    shown: image.slice(first, first + 12),
                    lengths: [text.length, image.length],
                  },
                ];
              }),
            },
          }),
      reauthored: device.reauthored,
      snapshots: device.snapshots,
      live: state.live,
      peak: state.peak,
    });
  }
}
const pages = await Promise.all(fields.map((into) => admin.query(stats, { field: into })));
const outcomes: Record<string, number> = { ...kindsOutcomes };
for (const device of devices)
  for (const [outcome, count] of device.outcomes)
    outcomes[outcome] = (outcomes[outcome] ?? 0) + count;
for (const device of devices) await device.close();
await admin.close();
await rm(root, { recursive: true, force: true });

const row: Row = {
  browser: "node",
  scale,
  subject: "proto",
  workload,
  phase: "once",
  ops: expected,
  ms,
  io: undefined,
  memory: { process: Footprint.read() },
};
const report = {
  browser: "node",
  rows: [row],
  timed: [epoch(started), epoch(ended)],
  wire: { sent: wire.sent, received: wire.received },
  ...(latencies.length === 0 ? {} : { latency: quantiles(latencies) }),
  ...(canonical.length === 0 ? {} : { canonical: quantiles(canonical) }),
  ...(visible.length === 0 ? {} : { visible: quantiles(visible) }),
  closes: devices.reduce((sum, device) => sum + device.closes, 0),
  conflicts: devices.reduce((sum, device) => sum + device.conflicts, 0),
  sent: quantiles(devices.flatMap((device) => device.sent)),
  batches: devices.reduce((sum, device) => sum + device.batches, 0),
  calls: devices.reduce((sum, device) => sum + device.calls, 0),
  pendingAtOpen: devices.reduce((sum, device) => sum + device.pendingAtOpen, 0),
  heldAtOpen: devices.reduce((sum, device) => sum + device.heldAtOpen, 0),
  reauthored: devices.reduce((sum, device) => sum + device.reauthored, 0),
  snapshots: devices.reduce((sum, device) => sum + device.snapshots, 0),
  outcomes,
  devices: checks,
  pages,
  ...extra,
};
if (out !== undefined) {
  const path = `${out}.backend.${scale}.${workload}.json`;
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, JSON.stringify(report, null, 2));
}
console.info(
  `proto bench ${workload}: ${ms.toFixed(1)} ms over ${expected} edits ${JSON.stringify({ outcomes, latency: report.latency, canonical: report.canonical, closes: report.closes, conflicts: report.conflicts, checks, pages })}`,
);
const converged = checks.every(
  (check) =>
    check.installed !== false &&
    check.valueMatches !== false &&
    check.rootMatches === true &&
    check.viewMatchesCanonical === true &&
    check.pending === 0 &&
    check.archiveMatches === true,
);
// `proto-kinds` pushes one stub of a record past Convex's argument limit, refused alone.
const refused =
  Object.keys(outcomes).some(
    (outcome) =>
      ![
        "merge",
        "head",
        "none",
        ...(workload === "proto-refuse" ? ["rejected"] : []),
        ...(workload === "proto-kinds" ? ["limitExceeded"] : []),
      ].includes(outcome),
  ) ||
  (workload === "proto-kinds" && outcomes["limitExceeded"] !== 1);
if (!converged || refused) {
  console.error(
    `proto bench ${workload}: devices parted from the deployment, or a push was refused`,
  );
  process.exitCode = 1;
}
clearTimeout(guard);
