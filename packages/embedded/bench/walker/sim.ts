/**
 * Model A end to end, in one process: a deployment that sequences every record (protocol §2.2,
 * §4.2, §4.4) and devices that author against their view, apply the feed by visible rank and check
 * every root (§2.6, §4.1). `crates/sequence/src/sim.rs` is the same.
 */
import type { Value } from "convex/values";

import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Diff } from "../../src/sequence/diff";
import { Pager } from "../../src/sequence/digest";
import { Writer } from "../../src/sequence/id";
import { direct, type Fix, Lanes, type Own, type Row, rowOf } from "../../src/sequence/lanes";
import {
  type Canon,
  editBytes,
  type Entry,
  positional,
  positionalEdits,
  type Record,
  recordMinted,
  type Write,
} from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { State, VIEW } from "../../src/sequence/state";
import { Values } from "../../src/sequence/values";

const invariant = (message: string): never => {
  throw new EmbeddedInvariantError(`sequence: ${message}`);
};

/** The one field a harness record writes. */
export function field(record: Record): Write {
  return record.fields[0] ?? invariant("a record with no field");
}

/**
 * How a push settled. A Head is its writer's own on its branch, as a merged record is: a later
 * record's `B` folds it as the deployment wrote it (protocol §4.4, `component/sequenced/base.ts`).
 */
export type Outcome = "merge" | "head" | "none";

/** What the deployment's pushes did over a run. */
export interface Tally {
  rebuilt: number;
  fixups: number;
  cycles: number;
  depth: number;
}

/** What one push did, for the cost report. */
export interface Work {
  rows: number;
  events: number;
}

const CHECKPOINT = 64;
const FIELD = new TextEncoder().encode("field");

export class Deployment {
  readonly rows: Row[] = [];
  head: State;
  readonly #checkpoints = new Map<number, State>();
  work: Work = { rows: 0, events: 0 };
  readonly tally: Tally = { rebuilt: 0, fixups: 0, cycles: 0, depth: 0 };
  /**
   * The last push's settled record, whether it merged, and the value of the `B` it ran on: what
   * the v2 candidate is held to.
   */
  last: readonly [Own, boolean, Value] | undefined;

  constructor(readonly kind: Kind) {
    this.head = new State(kind);
    this.#checkpoints.set(0, this.head.clone());
  }

  get seq(): number {
    return this.rows.length;
  }

  /** `canonical(seq)`: the newest checkpoint at or below it and the entries past it. */
  canonical(seq: number): State {
    if (seq === this.seq) return this.head.clone();
    const at = Math.floor(seq / CHECKPOINT) * CHECKPOINT;
    const start = this.#checkpoints.get(at) ?? invariant("no checkpoint");
    const state = start.clone();
    for (const row of this.rows.slice(at, seq))
      row.ops.forEach((canon, index) => state.apply(canon, [row.seq, index]));
    return state;
  }

  /** The deployment's write a Head entry at `seq` carries, as its writer's branch replays it. */
  written(seq: number): Own | undefined {
    const row = this.rows[seq - 1];
    return row?.headOf === undefined ? undefined : row.own;
  }

  /** Sequence `record` from replica `writer`, whose handler `run` writes from the `B` it reads. */
  push(writer: Writer, record: Record, run: (value: Value) => Value): [Outcome, Entry | undefined] {
    const base = field(record).base;
    const head = this.seq;
    const mine = (row: Row): boolean => rowOf(row, writer);
    const past: Own[] = [];
    for (const row of this.rows.slice(base))
      if (mine(row) && row.own !== undefined) past.push(row.own);
    let chain = base;
    for (let at = this.rows.length - 1; at >= 0; at--) {
      const row = this.rows[at] as Row;
      if (row.seq <= chain) break;
      if (mine(row) && row.own !== undefined) chain = Math.min(chain, row.own.base);
    }
    const floor = chain + 1;
    const alone = this.rows
      .slice(base)
      .every((row) => mine(row) && row.ops.every((canon) => !canon.fixup));
    this.work = { rows: 0, events: 0 };
    const fixes: Fix[] = [];
    let pinned: State | undefined;
    let view: State;
    if (alone) view = this.head;
    else {
      const start = this.canonical(floor - 1);
      const lanes = new Lanes(start, writer);
      const state = start.clone();
      for (const row of this.rows.slice(floor - 1, base)) {
        lanes.row(row);
        row.ops.forEach((canon, index) => state.apply(canon, [row.seq, index]));
      }
      for (const own of past)
        lanes.integrate(state, own, VIEW + own.counter, true, { seq: undefined }, [], fixes);
      this.work.rows += base + 1 - floor;
      this.work.events += lanes.events;
      pinned = start;
      view = state;
    }
    const rendered = view.render([]);
    const written = run(rendered);
    const compiled = Diff.edits(view, written, writer, record.clock);
    this.last = undefined;
    if (compiled.length === 0) return ["none", undefined];
    // A positional edit names a place in the view it was authored on: it merges only on a `B`
    // with that view's root (§4.4).
    const held = field(record).edits;
    const authored = positionalEdits(held);
    const placed =
      !authored.some(positional) ||
      (held.kind === "positional" && Values.bytes(new Pager().root(view), held.view) === 0);
    const merged = placed && Values.bytes(editBytes(compiled), editBytes(authored)) === 0;
    const author = Writer.head(writer, record.counter);
    const own: Own = merged
      ? { counter: record.counter, base, clock: record.clock, writer, edits: compiled, fixes }
      : {
          counter: record.counter,
          base,
          clock: 0,
          writer: author,
          edits: Diff.edits(view, written, author, 0),
          fixes,
        };
    this.last = [own, merged, rendered];
    const ops: Canon[] = [];
    if (pinned !== undefined) {
      const lanes = new Lanes(pinned, writer);
      for (const row of this.rows.slice(floor - 1)) lanes.row(row);
      this.work.rows += head + 1 - floor;
      lanes.integrate(this.head, own, head + 1, false, { seq: head + 1 }, ops, []);
      this.work.events += lanes.events;
    } else direct(this.head, own, head + 1, ops);
    if (!alone) {
      this.tally.rebuilt++;
      this.tally.depth = Math.max(this.tally.depth, head + 1 - floor);
    }
    for (const canon of ops)
      if (canon.fixup) {
        this.tally.fixups++;
        if (canon.op.kind === "place") this.tally.cycles++;
      }
    const seq = head + 1;
    const entry: Entry = {
      seq,
      writer: own.writer,
      counter: own.counter,
      headOf: merged ? undefined : { writer, counter: record.counter },
      root: new Pager().root(this.head),
      ops,
      resolved: [],
    };
    this.rows.push({
      seq,
      writer: own.writer,
      counter: own.counter,
      headOf: entry.headOf,
      ops,
      own,
    });
    if (seq % CHECKPOINT === 0) this.#checkpoints.set(seq, this.head.clone());
    return [merged ? "merge" : "head", entry];
  }
}

interface Pending {
  readonly record: Record;
  readonly fixes: readonly Fix[];
  readonly deps: readonly number[];
}

export class Device {
  canonical: State;
  seq = 0;
  readonly #rows: Row[] = [];
  #pending: Pending[] = [];
  readonly #bases = new Map<number, State>();
  #counter = 0;
  #clock = 0;
  readonly #refused = new Set<number>();
  /** Records answered Head whose entry has not landed, by counter: their bases stay pinned. */
  readonly #awaiting = new Map<number, number>();
  archived = 0;

  constructor(
    kind: Kind,
    readonly writer: Writer,
  ) {
    this.canonical = new State(kind);
  }

  get pending(): number {
    return this.#pending.length;
  }

  /** The device's pin: the lowest base among its unresolved records, or the seq it holds. */
  get pin(): number {
    let pin = this.seq;
    for (const held of this.#pending) pin = Math.min(pin, field(held.record).base);
    return pin;
  }

  #own(pending: Pending): Own {
    return {
      counter: pending.record.counter,
      base: field(pending.record).base,
      clock: pending.record.clock,
      writer: this.writer,
      edits: positionalEdits(field(pending.record).edits),
      fixes: pending.fixes,
    };
  }

  /** The pending records the view folds: all but those authored on a refused record's view. */
  #live(): Pending[] {
    const doomed = new Set(this.#refused);
    const live: Pending[] = [];
    for (const pending of this.#pending)
      if (pending.deps.some((dep) => doomed.has(dep))) doomed.add(pending.record.counter);
      else live.push(pending);
    return live;
  }

  #chain(pending: readonly Pending[]): number | undefined {
    if (pending.length === 0) return undefined;
    return this.#reach(Math.min(...pending.map((held) => field(held.record).base)));
  }

  #reach(from: number): number {
    let chain = from;
    for (let at = this.#rows.length - 1; at >= 0; at--) {
      const row = this.#rows[at] as Row;
      if (row.seq <= chain) break;
      if (row.own !== undefined) chain = Math.min(chain, row.own.base);
    }
    return chain;
  }

  /** The device's view, and the repairs that took. */
  view(): [State, Fix[]] {
    const live = this.#live();
    const floor = this.#chain(live);
    if (floor === undefined) return [this.canonical.clone(), []];
    const start = this.#bases.get(floor) ?? invariant("no pinned base");
    const lanes = new Lanes(start, this.writer);
    for (const row of this.#rows.slice(floor, this.seq)) lanes.row(row);
    const state = this.canonical.clone();
    const fixes: Fix[] = [];
    for (const pending of live)
      lanes.integrate(
        state,
        this.#own(pending),
        VIEW + pending.record.counter,
        true,
        { seq: undefined },
        [],
        fixes,
      );
    return [state, fixes];
  }

  /** Author a record: the handler `run` writes a value from the view it reads. */
  author(run: (value: Value) => Value): Record | undefined {
    const [view, fixes] = this.view();
    const deps = this.#live().map((held) => held.record.counter);
    const written = run(view.render([]));
    const edits = Diff.edits(view, written, this.writer, this.#clock);
    if (edits.length === 0) return undefined;
    this.#counter++;
    const record: Record = {
      counter: this.#counter,
      clock: this.#clock,
      since: this.#counter,
      fields: [
        {
          field: FIELD,
          base: this.seq,
          edits: { kind: "positional", view: new Pager().root(view), edits },
        },
      ],
    };
    this.#clock += recordMinted(record);
    if (!this.#bases.has(this.seq)) this.#bases.set(this.seq, this.canonical.clone());
    this.#pending.push({ record, fixes, deps });
    return record;
  }

  /**
   * Apply a canonical entry by visible rank, its ids checked, and check its root. `head` is the
   * deployment's write a Head entry of this device's record carries, which the device's branch
   * replays as its own.
   */
  receive(entry: Entry, head?: Own): void {
    if (entry.seq !== this.seq + 1) invariant(`entry ${entry.seq} after ${this.seq}`);
    entry.ops.forEach((canon, index) => this.canonical.apply(canon, [entry.seq, index]));
    if (Values.bytes(new Pager().root(this.canonical), entry.root ?? new Uint8Array(32)) !== 0)
      invariant(`entry ${entry.seq} reached another root`);
    let own: Own | undefined;
    if (entry.writer.hex === this.writer.hex) {
      const at = this.#pending.findIndex((held) => held.record.counter === entry.counter);
      if (at < 0) invariant("an own entry no record is pending for");
      const [pending] = this.#pending.splice(at, 1);
      own = this.#own(pending as Pending);
    } else if (entry.headOf !== undefined && entry.headOf.writer.hex === this.writer.hex) {
      this.#awaiting.delete(entry.headOf.counter);
      this.#refuse(entry.headOf.counter);
      own = head ?? invariant("an own Head entry without its write");
    }
    this.#rows.push({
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
  settle(counter: number, outcome: Outcome): void {
    if (outcome === "merge") return;
    if (outcome === "head") {
      const held = this.#pending.find((pending) => pending.record.counter === counter);
      if (held !== undefined) this.#awaiting.set(counter, field(held.record).base);
    }
    this.#refuse(counter);
    this.#forget();
  }

  #refuse(counter: number): void {
    const at = this.#pending.findIndex((held) => held.record.counter === counter);
    if (at >= 0) {
      this.#pending.splice(at, 1);
      this.#refused.add(counter);
      this.archived++;
    }
  }

  /** Drop the canonical states no branch can start from again. */
  #forget(): void {
    const bases = [
      ...this.#pending.map((held) => field(held.record).base),
      ...this.#awaiting.values(),
    ];
    if (bases.length === 0) {
      this.#bases.clear();
      return;
    }
    const floor = this.#reach(Math.min(...bases));
    for (const base of this.#bases.keys()) if (base < floor) this.#bases.delete(base);
  }
}

/** A short digest of some bytes, for a trace line. */
export function short(bytes: Uint8Array): string {
  return Hex.encode(new Hasher(Domain.FILE).fixed(bytes).finish().subarray(0, 8));
}
