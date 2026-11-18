import type { Value } from "convex/values";

import { EmbeddedInadmissibleError, EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Hex } from "../../lib/digest";
import { Diff } from "../diff";
import { Id, type Writer } from "../id";
import { Key } from "../key";
import { type Edit, type Path, type Step, child, readPath, writePath } from "../op";
import { type Kind, Schema } from "../schema";
import { Sorted } from "../sorted";
import { Values } from "../values";
import { Writers } from "../v2/codec";
import { Mint } from "../v2/mint";
import { Jobs, type Standing } from "./jobs";
import { Count, Mapping, Members, Register } from "./keyed";
import { List } from "./list";
import type { Placed } from "./positions";
import { type Form, type Frontier, type Op, Ops, type Row, type Side } from "./row";
import { type Dot, type Lens, NOBODY, NONE, PENDING, Rows, type Scope, Seen } from "./rows";
import type { Overlay } from "./stance";
import { type Cover, type Holds, Text } from "./text";
import { View } from "./view";
import { Work } from "./work";
import type {
  Dependents,
  Filter,
  Fold as FoldLaw,
  Frontier as FrontierLaw,
  Pending,
  Positioned,
  Purged,
  Ready,
  Replaced,
  Resolved,
  Rigid,
  Seed,
  Withheld,
} from "../../../../../docs/spec/fields/merge.yaml";
import type { Mismatch } from "../../../../../docs/spec/fields/ids.yaml";
import type { Counter, Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import type {
  Diff as DiffLaw,
  Omitted,
  Unwritten,
} from "../../../../../docs/spec/fields/kinds.yaml";
import type { Removed } from "../../../../../docs/spec/fields/log.yaml";

type Container =
  | { readonly kind: "text"; readonly text: Text }
  | { readonly kind: "list"; readonly list: List }
  | { readonly kind: "map"; readonly map: Mapping }
  | { readonly kind: "set"; readonly set: Members }
  | { readonly kind: "count"; readonly count: Count }
  | { readonly kind: "cell"; readonly cell: Register };

export interface Held {
  readonly path: Path;
  readonly container: Container;
}

interface Holding {
  readonly authored: boolean;
  readonly slot: number;
  readonly counter: number;
  readonly stamp: number;
  order: number;
  readonly frontier: Frontier;
  readonly ops: readonly Op[];
  at: number | undefined;
}

type Seat = readonly [Holding, number];

interface Carry {
  readonly path: string;
  readonly was: Id | undefined;
  readonly moved: boolean;
  readonly now: Id | undefined;
  readonly impure: boolean;
}

type Admit =
  | { readonly kind: "apply" }
  | { readonly kind: "hold" }
  | { readonly kind: "restore"; readonly reader: Writer };

const dot = (slot: number, counter: number): string => `${slot}:${counter}`;

const mismatch = (what: string): never => {
  throw new EmbeddedInvariantError(`sequence: ${what}`);
};

const BEHIND = "a counter at or below its writer's last";

const BENEATH = "a frontier or stamp below its snapshot's floor";

/** 32-bit FNV-1a: only ever compared with a sum this fold took, never written. */
const sum = (ops: readonly Op[]): number => {
  let hash = 0x811c9dc5;
  for (const byte of Ops.bytes(ops)) hash = Math.imul(hash ^ byte, 0x01000193);
  return hash >>> 0;
};

/** {@link Counter} */
const exhausted = (): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", {
    message: "a record whose counter or clock passes 2^53 - 1",
  });
};

const deep = (): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", {
    message: `a collaborative value nested past ${LIMITS.documentNesting} levels of its document`,
  });
};

const slot = (path: Path): string =>
  JSON.stringify(path.map((step) => ("key" in step ? [0, step.key] : [1, step.item.key])));

const step = (a: Step, b: Step): number => {
  if ("key" in a) return "key" in b ? Values.compare(a.key, b.key) : -1;
  return "key" in b ? 1 : Id.compare(a.item, b.item);
};

/** Paths in the order Rust's derived `Ord` gives `Vec<Step>`. */
const order = (a: Path, b: Path): number => {
  for (let at = 0; at < Math.min(a.length, b.length); at++) {
    const [left, right] = [a[at], b[at]];
    if (left === undefined || right === undefined) break;
    const compared = step(left, right);
    if (compared !== 0) return compared;
  }
  return a.length - b.length;
};

const nesting = (value: Value): number => {
  let deepest = 0;
  const stack: [Value, number][] = [[value, 0]];
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    const [held, depth] = next;
    if (Array.isArray(held)) for (const item of held) stack.push([item, depth + 1]);
    else {
      const fields = Values.object(held);
      if (fields === undefined) continue;
      for (const item of Object.values(fields))
        if (item !== undefined) stack.push([item, depth + 1]);
    }
    deepest = Math.max(deepest, depth + 1);
  }
  return deepest;
};

const entries = (rows: Rows, register: Register, out: Bytes): void => {
  const sorted = register.entries
    .map((entry) => ({ dot: rows.dot(entry.row), entry }))
    .sort((a, b) => {
      const [[one, at], [other, bt]] = [a.dot, b.dot];
      if (one.hex !== other.hex) return one.hex < other.hex ? -1 : 1;
      return at !== bt ? at - bt : a.entry.index - b.entry.index;
    });
  for (const {
    dot: [writer, counter],
    entry,
  } of sorted) {
    out.raw(writer.bytes);
    out.count(counter);
    out.u32(entry.index);
    if (entry.value === undefined) out.byte(0);
    else {
      out.byte(1);
      out.value(entry.value);
    }
  }
};

interface Knower {
  readonly counter: number;
  readonly slot: number;
  readonly by: number;
}

const knowers = (a: Knower | undefined, b: Knower | undefined): number =>
  (a?.counter ?? 0) - (b?.counter ?? 0) ||
  (a?.slot ?? 0) - (b?.slot ?? 0) ||
  (a?.by ?? 0) - (b?.by ?? 0);

const counters = (a: number | undefined, b: number | undefined): number => (a ?? 0) - (b ?? 0);

interface Naming {
  readonly id: Id;
  readonly by: string;
  readonly index: number;
  readonly seated: boolean;
}

const namings = (a: Naming | undefined, b: Naming | undefined): number => {
  if (a === undefined || b === undefined) return a === b ? 0 : a === undefined ? -1 : 1;
  return (
    Id.compare(a.id, b.id) ||
    (a.by < b.by ? -1 : a.by > b.by ? 1 : 0) ||
    a.index - b.index ||
    Number(a.seated) - Number(b.seated)
  );
};

/** {@link FoldLaw} */
export class Fold {
  #rows = new Rows();
  readonly #containers = new Map<string, Held>();
  readonly #held = new Map<string, Holding>();
  readonly #pending = new Map<number, Sorted<number>>();
  readonly #named = new Sorted<Naming>(namings);
  readonly #knowers = new Map<number, Sorted<Knower>>();
  readonly #out = new Map<number, Sorted<number>>();
  readonly #reach = new Map<number, string[]>();
  readonly #lenses: Lens[] = [];
  #order = 0;
  readonly work = new Work();

  /** {@link Depth}: the level of a value at a document's top key, under its object at level 1. */
  static readonly TOP = 2;

  constructor(
    readonly kind: Kind,
    readonly level: number,
  ) {}

  /** {@link Seed} */
  get #viewed(): boolean {
    return this.kind.kind === "text" || this.kind.kind === "rich";
  }

  /** {@link Seed} */
  encode(): Uint8Array {
    if (this.#held.size > 0) mismatch("a snapshot of a pending row");
    const kept = this.#sorted().filter(
      ({ path }) => !this.#under(path, (list, item) => list.retired(item)),
    );
    return Bytes.encode((out) => {
      const ids = new Writers();
      this.#rows.encode(out, ids, !this.#viewed);
      out.count(kept.length);
      for (const { path, container } of kept) {
        writePath(out, path, ids);
        if (container.kind === "text") container.text.encode(this.#rows, out, ids);
        else if (container.kind === "list") container.list.encode(out, ids);
        else if (container.kind === "map") {
          const declared = Schema.at(this.kind, path);
          container.map.encode(
            out,
            (key) => declared !== undefined && Schema.field(declared, key) !== undefined,
          );
        } else if (container.kind === "set") container.set.encode(out);
        else if (container.kind === "count") container.count.encode(out);
        else container.cell.encode(out);
      }
    });
  }

  static decode(kind: Kind, level: number, bytes: Uint8Array): Fold {
    const fold = new Fold(kind, level);
    const reader = new Reader(bytes);
    const ids = new Writers();
    fold.#rows = Rows.decode(reader, ids, !fold.#viewed);
    for (let at = reader.count(); at > 0; at--) {
      const path = readPath(reader, ids);
      const held = Schema.at(kind, path)?.kind ?? mismatch("a path the schema does not declare");
      const container: Container =
        held === "text" || held === "rich"
          ? { kind: "text", text: Text.decode(fold.#rows, reader, ids) }
          : held === "list" || held === "tree"
            ? { kind: "list", list: List.decode(reader, ids, held === "tree") }
            : held === "set"
              ? { kind: "set", set: Members.decode(reader) }
              : held === "count"
                ? { kind: "count", count: Count.decode(reader) }
                : held === "cell"
                  ? { kind: "cell", cell: Register.decode(reader) }
                  : { kind: "map", map: Mapping.decode(reader) };
      fold.#containers.set(slot(path), { path, container });
    }
    reader.finish();
    return fold;
  }

  holds(writer: Writer, counter: number): boolean {
    return this.#rows.find(writer, counter) !== undefined || this.#rows.floored(writer, counter);
  }

  get items(): number {
    let items = 0;
    for (const { container } of this.#containers.values()) {
      if (container.kind === "text") items += container.text.pos.length;
      if (container.kind === "list") items += container.list.length;
    }
    return items;
  }

  /** {@link Mismatch} */
  apply(row: Row): void {
    this.#admit(row, { kind: "apply" });
  }

  hold(row: Row): void {
    this.#admit(row, { kind: "hold" });
  }

  /** {@link Replaced}: holds `row` as `reader` held it before it reopened, out of the fold while what it names is gone, until that returns or its answer arrives. */
  restore(row: Row, reader: Writer): void {
    this.#admit(row, { kind: "restore", reader });
  }

  /** {@link Replaced}: folds each row `restore` held out, in the order it was held, once every row it stands on is restored. */
  refold(): void {
    const out = [...this.#held.values()]
      .filter((held) => held.at === undefined)
      .sort((a, b) => a.order - b.order);
    const jobs = new Jobs();
    const failed: unknown[] = [];
    for (const held of out)
      if (this.#held.get(dot(held.slot, held.counter)) === held && held.at === undefined)
        try {
          this.#rehold(held, jobs);
        } catch (error) {
          failed.push(error);
        }
    for (let job = jobs.pop(); job !== undefined; job = jobs.pop()) {
      const held = this.#held.get(dot(job.slot, job.counter));
      if (held?.at === undefined && held !== undefined)
        try {
          this.#rehold(held, jobs);
        } catch (error) {
          failed.push(error);
        }
    }
    if (failed.length > 0) throw failed[0];
  }

  #admit(row: Row, admit: Admit): void {
    if (this.#rows.floored(row.writer, row.counter)) return;
    if (!this.#viewed && (this.#rows.below(row.frontier, row.writer) || this.#rows.sunk(row.stamp)))
      mismatch(BENEATH);
    const held = this.#rows.find(row.writer, row.counter);
    if (held !== undefined) {
      if (this.#rows.meta(held).sum !== sum(row.ops)) mismatch("a row held under other ops");
      return;
    }
    const applied = admit.kind === "apply";
    if (!this.ready(row) || (applied && this.#waits(row)))
      mismatch("a row before a row its frontier names");
    const restored = admit.kind === "restore";
    const authored = admit.kind === "restore" && admit.reader.hex === row.writer.hex;
    const behind = row.counter <= this.#rows.highest(row.writer);
    if (behind && !restored) mismatch(BEHIND);
    const slot = this.#rows.slot(row.writer);
    let at: number | undefined;
    if (!behind && (authored || applied || !this.#blocked(slot, row.counter, row.frontier))) {
      const folded = this.#fold(
        row.writer,
        row.counter,
        row.stamp,
        row.frontier,
        row.ops,
        !applied,
      );
      if (typeof folded === "number") at = folded;
      else if (!restored || !this.#gone(row.ops)) throw folded;
    }
    const jobs = new Jobs();
    if (applied) this.#answer(row.frontier, jobs);
    else {
      this.#order += 1;
      this.#enter({
        authored,
        slot,
        counter: row.counter,
        stamp: row.stamp,
        order: this.#order,
        frontier: row.frontier,
        ops: row.ops,
        at,
      });
    }
    if (at !== undefined) this.#waiters(slot, row.counter, false, jobs);
    this.#rejoin(jobs);
  }

  #fold(
    writer: Writer,
    counter: number,
    stamp: number,
    frontier: Frontier,
    ops: readonly Op[],
    pending: boolean,
  ): number | EmbeddedInvariantError {
    const at = this.#rows.add(writer, counter, stamp);
    const meta = this.#rows.meta(at);
    meta.sum = sum(ops);
    meta.pending = pending;
    const seen = this.#rows.knows(frontier, at);
    for (const [index, op] of ops.entries()) {
      if (this.#under(op.path, (list, item) => list.stripped(item))) continue;
      try {
        this.#check(op);
      } catch (error) {
        for (let undo = index - 1; undo >= 0; undo--) {
          const done = ops[undo];
          if (done !== undefined) this.#unput(done, at, undo);
        }
        this.#forget(at);
        if (error instanceof EmbeddedInvariantError) return error;
        throw error;
      }
      this.#put(op, seen, at, index, pending);
    }
    if (!pending) this.#settled(at, ops);
    return at;
  }

  #settled(at: number, ops: readonly Op[]): void {
    for (const [index, op] of ops.entries()) {
      const kind = op.form.kind;
      const container = this.#containers.get(slot(op.path))?.container;
      if ((kind === "delete" || kind === "mark") && container?.kind === "text")
        container.text.settled([at, index]);
    }
  }

  #forget(at: number): void {
    for (const key of this.#reach.get(at) ?? []) {
      const held = this.#containers.get(key)?.container;
      if (held?.kind === "text") held.text.forget(at);
      if (held?.kind === "list") held.list.forget(at);
    }
    this.#reach.delete(at);
    this.#rows.forget(at);
  }

  #enroll(slot: number, counter: number, ops: readonly Op[]): void {
    const by = dot(slot, counter);
    for (const [index, op] of ops.entries())
      Ops.names(op, (id, seated) => this.#named.add({ id, by, index, seated }));
  }

  #disenroll(slot: number, counter: number, ops: readonly Op[]): void {
    const by = dot(slot, counter);
    for (const [index, op] of ops.entries())
      Ops.names(op, (id, seated) => this.#named.delete({ id, by, index, seated }));
  }

  #enter(held: Holding): void {
    this.#enroll(held.slot, held.counter, held.ops);
    for (const [writer, counter] of held.frontier.entries) {
      const slot = this.#rows.slot(writer);
      if (slot === held.slot) continue;
      let known = this.#knowers.get(slot);
      if (known === undefined) {
        known = new Sorted<Knower>(knowers);
        this.#knowers.set(slot, known);
      }
      known.add({ counter, slot: held.slot, by: held.counter });
    }
    if (held.at === undefined) this.#outs(held.slot).add(held.counter);
    this.#hold(held);
  }

  #leave(slot: number, counter: number): Holding | undefined {
    const held = this.#held.get(dot(slot, counter));
    if (held === undefined) return undefined;
    this.#unhold(slot, counter);
    this.#disenroll(slot, counter, held.ops);
    for (const [writer, through] of held.frontier.entries) {
      const known = this.#rows.known(writer);
      if (known !== undefined)
        this.#knowers.get(known)?.delete({ counter: through, slot, by: counter });
    }
    this.#out.get(slot)?.delete(counter);
    return held;
  }

  #outs(slot: number): Sorted<number> {
    let out = this.#out.get(slot);
    if (out === undefined) {
      out = new Sorted<number>(counters);
      this.#out.set(slot, out);
    }
    return out;
  }

  /** {@link Withheld} */
  #blocked(slot: number, counter: number, frontier: Frontier): boolean {
    const out = (slot: number, writer: Writer, through: number): boolean => {
      const answered = this.#rows.answered(writer);
      if (answered >= through) return false;
      for (const held of this.#out.get(slot)?.from(answered + 1) ?? []) return held <= through;
      return false;
    };
    return (
      out(slot, this.#rows.named(slot), counter - 1) ||
      frontier.entries.some(([writer, through]) => {
        const other = this.#rows.known(writer);
        return other !== undefined && other !== slot && out(other, writer, through);
      })
    );
  }

  /** {@link Withheld} */
  #waiters(slot: number, counter: number, folded: boolean, into: Jobs): void {
    const add = (by: number, on: number): void => {
      const held = this.#held.get(dot(by, on));
      if (held !== undefined && (held.at !== undefined) === folded && !held.authored)
        into.add(held);
    };
    const later = folded
      ? (this.#pending.get(slot)?.from(counter + 1) ?? [])
      : (this.#out.get(slot)?.from(counter + 1) ?? []);
    for (const on of later) add(slot, on);
    for (const knower of this.#knowers.get(slot)?.from({ counter, slot: 0, by: 0 }) ?? [])
      add(knower.slot, knower.by);
  }

  /** {@link Withheld} */
  #wake(slot: number, counter: number): void {
    const jobs = new Jobs();
    this.#waiters(slot, counter, false, jobs);
    this.#rejoin(jobs);
  }

  /** {@link Withheld} */
  #answer(frontier: Frontier, jobs: Jobs): void {
    for (const [writer, through] of frontier.entries) {
      const slot = this.#rows.known(writer);
      if (slot === undefined) continue;
      for (const out of this.#out.get(slot)?.from(this.#rows.answered(writer) + 1) ?? []) {
        if (out > through) break;
        this.#waiters(slot, out, false, jobs);
      }
    }
    this.#rows.answer(frontier);
  }

  /** {@link Unheld}: `refusing`, a row left out naming what is gone is spent rather than holding out what stands behind it. */
  #rejoin(jobs: Jobs, refusing = false): void {
    const failed: unknown[] = [];
    for (let job = jobs.pop(); job !== undefined; job = jobs.pop()) {
      const held = this.#held.get(dot(job.slot, job.counter));
      if (held === undefined) continue;
      try {
        this.#rehold(held, jobs);
      } catch (error) {
        failed.push(error);
      }
      const writer = this.#rows.named(job.slot);
      if (
        held.at !== undefined ||
        this.#held.get(dot(job.slot, job.counter)) !== held ||
        job.counter <= this.#rows.answered(writer)
      )
        continue;
      if (refusing && !this.#blocked(held.slot, held.counter, held.frontier)) {
        this.#rows.spend(writer, held.counter);
        this.#waiters(held.slot, held.counter, false, jobs);
      } else
        try {
          this.#holdOut(held);
        } catch (error) {
          failed.push(error);
        }
    }
    if (failed.length > 0) throw failed[0];
  }

  /** {@link Withheld} */
  #holdOut(from: Holding): void {
    const taken = new Jobs();
    const queue: Holding[] = [from];
    for (let held = queue.pop(); held !== undefined; held = queue.pop()) {
      const next = new Jobs();
      this.#waiters(held.slot, held.counter, true, next);
      this.#dependents(held, next);
      for (const job of next.ascending) {
        const found = this.#held.get(dot(job.slot, job.counter));
        if (found?.at === undefined || taken.has(job)) continue;
        taken.add(job);
        queue.push(found);
      }
    }
    const failed: unknown[] = [];
    for (const job of [...taken.ascending].reverse())
      try {
        this.#take(job);
      } catch (error) {
        failed.push(error);
      }
    if (failed.length > 0) throw failed[0];
  }

  /** {@link Ready} */
  ready(row: Row): boolean {
    return this.#names(row.writer, row.frontier);
  }

  /** {@link Withheld} */
  #names(of: Writer, frontier: Frontier): boolean {
    return frontier.entries.every(([writer, counter]) => {
      if (writer.hex === of.hex || this.#rows.highest(writer) >= counter) return true;
      const slot = this.#rows.known(writer);
      if (slot === undefined) return false;
      for (const _ of this.#out.get(slot)?.from(counter) ?? []) return true;
      return false;
    });
  }

  #hold(held: Holding): void {
    this.#held.set(dot(held.slot, held.counter), held);
    let counters = this.#pending.get(held.slot);
    if (counters === undefined) {
      counters = new Sorted<number>((a, b) => (a ?? 0) - (b ?? 0));
      this.#pending.set(held.slot, counters);
    }
    counters.add(held.counter);
  }

  #unhold(slot: number, counter: number): void {
    this.#held.delete(dot(slot, counter));
    this.#pending.get(slot)?.delete(counter);
  }

  /** {@link Ready} */
  #waits(row: Row): boolean {
    const below = (writer: Writer, counter: number): boolean => {
      const slot = this.#rows.known(writer);
      const first = slot === undefined ? undefined : this.#pending.get(slot)?.first;
      return first !== undefined && first <= counter;
    };
    return (
      below(row.writer, row.counter - 1) ||
      row.frontier.entries.some(
        ([writer, counter]) => writer.hex !== row.writer.hex && below(writer, counter),
      )
    );
  }

  /** {@link Ready} */
  spend(writer: Writer, counter: number): void {
    this.#rows.spend(writer, counter);
    const slot = this.#rows.known(writer);
    if (slot !== undefined) this.#wake(slot, counter);
  }

  /** {@link Resolved} */
  author(
    frontier: Frontier | undefined,
    [writer, counter]: readonly [Writer, number],
    [minter, clock]: readonly [Writer, number],
    edits: readonly Edit[],
  ): Op[] {
    if (frontier !== undefined && this.#rows.below(frontier, writer)) mismatch(BENEATH);
    if (this.holds(writer, counter)) mismatch("a record authored twice");
    if (counter <= this.#rows.highest(writer)) mismatch(BEHIND);
    const named = frontier ?? this.#rows.frontier();
    const at = this.#rows.add(writer, counter, PENDING);
    this.#rows.meta(at).pending = true;
    const [seen, lens] = this.#position(frontier, at);
    const ops: Op[] = [];
    const mint = { clock };
    try {
      for (const edit of edits) {
        const op = this.#resolve(edit, [seen, lens], minter, mint);
        if (mint.clock > Number.MAX_SAFE_INTEGER + 1) exhausted();
        this.#check(op);
        this.#put(op, seen, at, ops.length, true);
        ops.push(op);
      }
      this.#nests(ops);
    } catch (error) {
      for (let undo = ops.length - 1; undo >= 0; undo--) {
        const done = ops[undo];
        if (done !== undefined) this.#unput(done, at, undo);
      }
      this.#unposition(lens, at);
      this.#forget(at);
      throw error;
    }
    this.#unposition(lens, at);
    const meta = this.#rows.meta(at);
    meta.sum = sum(ops);
    this.#order += 1;
    this.#enter({
      authored: true,
      slot: meta.writer,
      counter,
      stamp: PENDING,
      order: this.#order,
      frontier: named,
      ops,
      at,
    });
    return ops;
  }

  /** {@link Positioned} */
  #position(frontier: Frontier | undefined, at: number): readonly [Seen, number | undefined] {
    if (frontier === undefined || this.#rows.namesAll(frontier, at)) return [Seen.all(), undefined];
    const slot = this.#rows.meta(at).writer;
    let lens = this.#lenses.findIndex((held) => held.slot === slot);
    if (lens < 0) lens = this.#lenses.push(this.#rows.lens(slot)) - 1;
    const held = this.#lenses[lens] ?? mismatch("a lens it does not hold");
    const through = this.#rows.through(frontier);
    const old = held.seen.through ?? [];
    held.seen.through = through;
    const [entering, leaving]: readonly [number[], number[]] = [[], []];
    this.#rows.moved(old, through, entering, leaving);
    this.#absorb(lens, entering, leaving);
    held.seen.own = this.#rows.owned(at);
    return [this.#rows.knows(frontier, at), lens];
  }

  #unposition(lens: number | undefined, at: number): void {
    if (lens === undefined) return;
    const held = this.#lenses[lens];
    if (held === undefined) return;
    held.seen.own = NOBODY;
    if (!held.seen.knows(this.#rows.meta(at))) this.#absorb(lens, [], [at]);
  }

  #absorb(lens: number, entering: readonly number[], leaving: readonly number[]): void {
    this.work.excluded += entering.length + leaving.length;
    const held = this.#lenses[lens];
    if (held === undefined) return;
    const lists = new Map<string, readonly [number[], number[]]>();
    const group = (rows: readonly number[], joining: boolean): void => {
      for (const row of rows)
        for (const key of this.#reach.get(row) ?? []) {
          let sides = lists.get(key);
          if (sides === undefined) {
            sides = [[], []];
            lists.set(key, sides);
          }
          sides[joining ? 0 : 1].push(row);
        }
    };
    group(entering, true);
    group(leaving, false);
    for (const [key, [into, out]] of lists) {
      const container = this.#containers.get(key)?.container;
      if (container?.kind === "text")
        for (const row of [...into, ...out])
          container.text.absorb(this.#rows, lens, held.seen, row, this.work);
      else if (container?.kind === "list")
        container.list.absorb(this.#rows, [lens, held], [into, out], this.work);
    }
  }

  /** {@link DiffLaw} */
  write(
    frontier: Frontier | undefined,
    dot: readonly [Writer, number],
    mint: readonly [Writer, number],
    written: Value,
  ): Op[] {
    if (frontier !== undefined && this.#rows.below(frontier, dot[0])) mismatch(BENEATH);
    const seen = this.#rows.seen(frontier, NONE);
    const view = new View(this.kind, this.#rows, this.#containers, slot, seen, this.work);
    const edits = Mint.renumber(Diff.edits(view, written, mint[0], mint[1]), mint[0], mint[1]);
    return this.author(frontier, dot, mint, edits);
  }

  /** {@link Pending} */
  settle(writer: Writer, counter: number, stamp: number): void {
    if (!this.#viewed && this.#rows.sunk(stamp)) mismatch(BENEATH);
    const known = this.#rows.known(writer);
    const out = known === undefined ? undefined : this.#held.get(dot(known, counter));
    if (out !== undefined && out.at === undefined) {
      const jobs = new Jobs();
      this.#rehold(out, jobs);
      this.#rejoin(jobs);
    }
    const at = this.#rows.find(writer, counter);
    if (at === undefined) return mismatch("a row settled that is not held");
    const meta = this.#rows.meta(at);
    const held = this.#leave(meta.writer, counter);
    if (held === undefined) return mismatch("a row settled that is not pending");
    const jobs = new Jobs();
    this.#answer(held.frontier, jobs);
    this.#settled(at, held.ops);
    meta.pending = false;
    if (meta.stamp !== stamp) {
      const landing: (() => void)[] = [];
      const listed = new Set<string>();
      for (const op of held.ops) this.#lift(op, at, stamp, landing, listed);
      this.#rows.restamp(at, stamp);
      for (const land of landing) land();
    }
    this.#rejoin(jobs);
  }

  /** {@link Pending} */
  pending(writer: Writer, counter: number): boolean {
    const slot = this.#rows.known(writer);
    return slot !== undefined && this.#held.has(dot(slot, counter));
  }

  /** {@link Dependents} */
  #dependents(replaced: Holding, jobs: Jobs): void {
    const own = dot(replaced.slot, replaced.counter);
    for (const op of replaced.ops)
      for (const { by } of this.#naming(op)) {
        if (by === own) continue;
        const standing = this.#held.get(by);
        if (standing !== undefined) jobs.add(standing);
      }
  }

  *#naming(op: Op): Generator<Naming> {
    const run = Ops.run(op);
    if (run === undefined) return;
    for (const naming of this.#named.from({ id: run[0], by: "", index: -1, seated: false })) {
      if (Id.compare(naming.id, run[1]) > 0) return;
      yield naming;
    }
  }

  /** {@link Replaced} */
  replace(writer: Writer, counter: number, row: Row | undefined): void {
    this.#swap(writer, counter, row, false);
  }

  /** {@link Unheld}: the deployment refuses its held row, and with it each row the refusal leaves out naming what is gone. */
  refuse(writer: Writer, counter: number): void {
    if (!this.pending(writer, counter)) return mismatch("a row replaced that is not pending");
    this.#rows.spend(writer, counter);
    this.#swap(writer, counter, undefined, true);
  }

  #swap(writer: Writer, counter: number, row: Row | undefined, refusing: boolean): void {
    const slotted = this.#rows.known(writer) ?? NONE;
    const key = dot(slotted, counter);
    const first = this.#held.get(key);
    if (first === undefined) return mismatch("a row replaced that is not pending");
    if (row !== undefined) {
      const seated = this.#seats(first, row);
      if (seated !== undefined) {
        this.#reseat(first, row, seated.seats);
        if (seated.above !== undefined) this.#raise(seated.above);
        return;
      }
    }
    const jobs = first.at === undefined ? new Jobs() : this.#closure(first);
    jobs.add(first);
    const failed: unknown[] = [];
    for (const job of [...jobs.ascending].reverse())
      try {
        this.#take(job);
      } catch (error) {
        failed.push(error);
      }
    this.#leave(slotted, counter);
    if (row === undefined) this.#waiters(slotted, counter, false, jobs);
    else
      this.#enter({
        authored: first.authored,
        slot: slotted,
        counter,
        stamp: first.stamp,
        order: first.order,
        frontier: row.frontier,
        ops: row.ops,
        at: undefined,
      });
    try {
      this.#rejoin(jobs, refusing);
    } catch (error) {
      failed.push(error);
    }
    if (failed.length > 0) throw failed[0];
  }

  /** {@link Dependents} */
  #closure(first: Standing): Jobs {
    const jobs = new Jobs();
    jobs.add(first);
    let walked: Standing | undefined = first;
    while (walked !== undefined) {
      const reached = this.#held.get(dot(walked.slot, walked.counter));
      if (reached !== undefined) {
        this.work.walked +=
          1 + reached.ops.reduce((runs, op) => runs + (Ops.run(op) === undefined ? 0 : 1), 0);
        const found = new Jobs();
        this.#dependents(reached, found);
        for (const job of found.ascending)
          if (this.#held.get(dot(job.slot, job.counter))?.at !== undefined) jobs.add(job);
      }
      walked = jobs.after(walked);
    }
    return jobs;
  }

  /** {@link Replaced} */
  #raise(closure: Jobs): void {
    for (const job of closure.ascending) {
      this.#order += 1;
      const held = this.#held.get(dot(job.slot, job.counter));
      if (held !== undefined) held.order = this.#order;
    }
  }

  /** {@link Replaced} */
  #seats(first: Holding, row: Row): { seats: Seat[]; above: Jobs | undefined } | undefined {
    if (first.at === undefined || !this.#returns(first, row.frontier)) return undefined;
    const moved = !first.frontier.equals(row.frontier);
    const seats = new Map<string, Seat>();
    const work: Seat[] = [];
    const seat = (held: Holding, index: number): void => {
      const key = `${dot(held.slot, held.counter)}:${index}`;
      if (seats.has(key)) return;
      const found: Seat = [held, index];
      seats.set(key, found);
      work.push(found);
    };
    const above: Holding[] = [];
    const length = Math.max(first.ops.length, row.ops.length);
    for (let index = 0; index < length; index++) {
      const was = first.ops[index];
      const now = row.ops[index];
      if (was !== undefined && now !== undefined && Ops.same(was, now)) {
        if (moved && Ops.ranged(was)) seat(first, index);
        continue;
      }
      const minting = was !== undefined && Ops.minted(was) > 0;
      if (now !== undefined) {
        const held = minting || Ops.minted(now) > 0;
        if (held && (was === undefined || !Ops.sameMint(was, now))) return undefined;
        if (!this.#admits(now, held)) return undefined;
        this.#above(now, first, above);
      } else if (minting) return undefined;
      seat(first, index);
    }
    let closure: Jobs | undefined;
    if (above.length > 0) {
      closure = this.#closure(first);
      const raised = closure;
      if (above.some((minter) => raised.has(minter))) return undefined;
    }
    for (let next = work.pop(); next !== undefined; next = work.pop()) {
      const [held, index] = next;
      const op = held.ops[index];
      if (op === undefined) continue;
      for (const naming of this.#naming(op)) {
        if (!naming.seated) continue;
        const standing = this.#held.get(naming.by);
        if (standing?.at !== undefined) seat(standing, naming.index);
      }
    }
    return {
      seats: [...seats.values()].sort(
        ([a, at], [b, bt]) =>
          a.order - b.order || a.slot - b.slot || a.counter - b.counter || at - bt,
      ),
      above: closure,
    };
  }

  /** {@link Replaced} */
  #above(op: Op, first: Holding, into: Holding[]): void {
    Ops.names(op, (id, seated) => {
      const minted = this.#minter(op, id, seated);
      if (minted === undefined) return;
      const key = dot(minted.writer, minted.counter);
      if (key === dot(first.slot, first.counter)) return;
      const minter = this.#held.get(key);
      if (minter !== undefined && minter.order >= first.order) into.push(minter);
    });
  }

  #minter(op: Op, id: Id, seated: boolean): Dot | undefined {
    const row = (held: number | undefined): Dot | undefined =>
      held === undefined ? undefined : this.#rows.meta(held);
    if (seated) {
      const container = this.#containers.get(slot(op.path))?.container;
      return container?.kind === "text"
        ? container.text.minter(this.#rows, id)
        : container?.kind === "list"
          ? row(container.list.minter(Ops.parent(op), id))
          : undefined;
    }
    const list = this.#list(op.path);
    if (list?.items.has(id.key) === true) return row(list.placer(id));
    const at = op.path.findIndex((step) => "item" in step && step.item.key === id.key);
    return at < 0 ? undefined : row(this.#list(op.path.slice(0, at))?.placer(id));
  }

  /** {@link Rigid} */
  #carried(first: Holding, row: Row, seats: readonly Seat[]): Set<string> {
    const own = dot(first.slot, first.counter);
    const seated = new Set(
      seats.map(([held, index]) => `${dot(held.slot, held.counter)}:${index}`),
    );
    const unchanged: Seat[] = [];
    for (let index = 0; index < first.ops.length; index++)
      if (!seated.has(`${own}:${index}`)) unchanged.push([first, index]);
    const runs: Carry[] = [];
    const starts = new Map<string, [number, number, number][]>();
    const visit = ([held, index]: Seat, kept: boolean): void => {
      const op = held.ops[index];
      const run = op === undefined ? undefined : Ops.run(op);
      if (op === undefined || run === undefined || op.form.kind !== "insert") return;
      if (this.#text(op.path) === undefined) return;
      const path = slot(op.path);
      const now = dot(held.slot, held.counter) === own && !kept ? row.ops[index] : undefined;
      const moved = now !== undefined && !Ops.same(now, op);
      let impure = false;
      if (kept)
        for (const naming of this.#naming(op)) {
          if (!naming.seated || naming.by === own) continue;
          const standing = this.#held.get(naming.by);
          impure = standing?.at !== undefined && !seated.has(`${naming.by}:${naming.index}`);
          if (impure) break;
        }
      const group = `${path}|${run[0].writer.hex}`;
      const spans = starts.get(group) ?? [];
      starts.set(group, spans);
      spans.push([run[0].clock, run[1].clock, runs.length]);
      runs.push({
        path,
        was: Ops.anchor(op.form.side, op.form.left, op.form.right),
        moved,
        now:
          moved && now?.form.kind === "insert"
            ? Ops.anchor(now.form.side, now.form.left, now.form.right)
            : undefined,
        impure,
      });
    };
    for (const seat of seats) visit(seat, false);
    for (const seat of unchanged) visit(seat, true);
    for (const spans of starts.values()) spans.sort((a, b) => a[0] - b[0]);
    const find = (path: string, id: Id): number | undefined => {
      const spans = starts.get(`${path}|${id.writer.hex}`) ?? [];
      let [low, high] = [0, spans.length];
      while (low < high) {
        const middle = (low + high) >>> 1;
        if ((spans[middle]?.[0] ?? Infinity) <= id.clock) low = middle + 1;
        else high = middle;
      }
      const span = spans[low - 1];
      return span !== undefined && id.clock <= span[1] ? span[2] : undefined;
    };
    const labels: (number | undefined)[] = runs.map(() => undefined);
    for (let start = 0; start < runs.length; start++) {
      const climbed: number[] = [];
      let at = start;
      let label: number;
      for (;;) {
        const known = labels[at];
        if (known !== undefined) {
          label = known;
          break;
        }
        const held = runs[at];
        const up =
          held === undefined || held.moved || held.was === undefined
            ? undefined
            : find(held.path, held.was);
        if (up === undefined || climbed.length >= runs.length) {
          label = at;
          break;
        }
        climbed.push(at);
        at = up;
      }
      labels[at] = label;
      for (const below of climbed) labels[below] = label;
    }
    const label = (path: string, id: Id): number | undefined => {
      const at = find(path, id);
      return at === undefined ? undefined : labels[at];
    };
    const spoiled = new Set<number>();
    for (const [at, held] of runs.entries()) {
      const under = labels[at];
      if (held.impure && under !== undefined) spoiled.add(under);
      if (!held.moved) continue;
      for (const id of [held.was, held.now]) {
        const landed = id === undefined ? undefined : label(held.path, id);
        if (landed !== undefined) spoiled.add(landed);
      }
    }
    const carried = new Set<string>();
    for (const [held, index] of seats) {
      if (dot(held.slot, held.counter) === own) continue;
      const op = held.ops[index];
      const form = op?.form;
      if (op === undefined || form === undefined) continue;
      if (form.kind !== "delete" && form.kind !== "mark") continue;
      const path = slot(op.path);
      const under = label(path, form.first);
      if (under !== undefined && label(path, form.last) === under && !spoiled.has(under))
        carried.add(`${dot(held.slot, held.counter)}:${index}`);
    }
    return carried;
  }

  #reseat(first: Holding, row: Row, seats: readonly Seat[]): void {
    const carried = this.#carried(first, row, seats);
    const kept = ([held, index]: Seat): boolean =>
      carried.has(`${dot(held.slot, held.counter)}:${index}`);
    const covers = new Map<string, Cover[]>();
    for (const seat of seats) {
      const [held, index] = seat;
      const op = held.ops[index];
      if (!kept(seat) || op === undefined || held.at === undefined) continue;
      const path = slot(op.path);
      const listed = covers.get(path) ?? [];
      covers.set(path, listed);
      listed.push([held.at, index]);
    }
    for (const held of covers.values()) held.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    for (const seat of [...seats].reverse()) {
      if (kept(seat)) continue;
      const [held, index] = seat;
      const op = held.ops[index];
      if (op === undefined || held.at === undefined) continue;
      if (Ops.minted(op) === 0) this.#unput(op, held.at, index);
      else if (!this.#unseat(op)) mismatch("a row moved under a row still held");
    }
    this.#leave(first.slot, first.counter);
    const swapped: Holding = { ...first, frontier: row.frontier, ops: row.ops };
    this.#enter(swapped);
    if (first.at !== undefined) this.#rows.meta(first.at).sum = sum(row.ops);
    for (const seat of seats) {
      if (kept(seat)) continue;
      const [was, index] = seat;
      const held = was === first ? swapped : was;
      const op = held.ops[index];
      if (op === undefined || held.at === undefined) continue;
      this.work.reseated += 1;
      if (Ops.minted(op) === 0)
        this.#put(op, this.#rows.knows(held.frontier, held.at), held.at, index, true);
      else this.#settleSeat(op, [held.at, index], covers.get(slot(op.path)) ?? []);
    }
  }

  #bare(op: Op, row: number): boolean {
    const container = this.#containers.get(slot(op.path))?.container;
    const form = op.form;
    if (form.kind === "insert" && container?.kind === "text")
      return container.text.bare(form.first, Array.from(form.text).length, row);
    if (form.kind === "place" && container?.kind === "list")
      return form.values.every((_, offset) => container.list.bare(form.first.add(offset), row));
    if (form.kind === "move" && container?.kind === "list")
      return container.list.bare(form.key, row);
    return true;
  }

  #unseat(op: Op): boolean {
    const container = this.#containers.get(slot(op.path))?.container;
    const form = op.form;
    if (form.kind === "insert" && container?.kind === "text")
      return container.text.unseat(form.first, Array.from(form.text).length, this.work);
    if (form.kind === "place" && container?.kind === "list")
      return container.list.unseat(form.parent, form.first, form.values.length, this.work);
    if (form.kind === "move" && container?.kind === "list")
      return container.list.unseat(form.parent, form.key, 1, this.work);
    return false;
  }

  #settleSeat(op: Op, [row, index]: Cover, carried: readonly Cover[]): void {
    const container = this.#containers.get(slot(op.path))?.container;
    const scope: Scope = { rows: this.#rows, lenses: this.#lenses, work: this.work };
    const form = op.form;
    if (form.kind === "insert" && container?.kind === "text")
      container.text.reseat(
        [form.left, form.right, form.side],
        [form.first, Array.from(form.text).length],
        [[row, index], carried],
        this.#holding,
        scope,
      );
    else if (form.kind === "place" && container?.kind === "list")
      container.list.reseat(
        [form.parent, form.left, form.right, form.side],
        form.first,
        form.values.length,
        scope,
      );
    else if (form.kind === "move" && container?.kind === "list")
      container.list.reseat([form.parent, form.left, form.right, form.side], form.key, 1, scope);
  }

  #take(job: Standing): void {
    const held = this.#held.get(dot(job.slot, job.counter));
    if (held?.at === undefined) return;
    const { at, ops } = held;
    if (!ops.every((op) => this.#bare(op, at))) mismatch("a row removed under a row still held");
    for (let undo = ops.length - 1; undo >= 0; undo--) {
      const op = ops[undo];
      if (op !== undefined && !this.#unput(op, at, undo))
        mismatch("a row removed under a row still held");
    }
    this.#forget(at);
    held.at = undefined;
    this.#outs(held.slot).add(held.counter);
  }

  #rehold(held: Holding, jobs: Jobs): void {
    if (held.at !== undefined) return;
    if (!this.#returns(held, held.frontier) || this.#gone(held.ops)) return;
    const writer = this.#rows.named(held.slot);
    const at = this.#fold(writer, held.counter, held.stamp, held.frontier, held.ops, true);
    if (typeof at !== "number") return;
    this.work.reheld += 1;
    this.#order += 1;
    held.at = at;
    held.order = this.#order;
    this.#out.get(held.slot)?.delete(held.counter);
    this.#waiters(held.slot, held.counter, false, jobs);
    const found = new Jobs();
    this.#dependents(held, found);
    const failed: unknown[] = [];
    for (const job of found.ascending) {
      if (jobs.has(job)) continue;
      jobs.add(job);
      try {
        this.#take(job);
      } catch (error) {
        failed.push(error);
      }
    }
    if (failed.length > 0) throw failed[0];
  }

  /** {@link Withheld} */
  #returns(held: Holding, frontier: Frontier): boolean {
    return (
      this.#names(this.#rows.named(held.slot), frontier) &&
      (held.authored || !this.#blocked(held.slot, held.counter, frontier))
    );
  }

  /** {@link Replaced} */
  #gone(ops: readonly Op[]): boolean {
    const minted = new Set<string>();
    for (const op of ops) Ops.mints(op, (id) => minted.add(id.key));
    return ops.some((op) => {
      let gone = false;
      Ops.names(op, (id) => {
        gone ||= !minted.has(id.key) && !this.#present(op, id);
      });
      return gone;
    });
  }

  #present(op: Op, id: Id): boolean {
    const list = this.#list(op.path);
    return (
      op.path.some(
        (step, at) =>
          "item" in step &&
          step.item.key === id.key &&
          this.#list(op.path.slice(0, at))?.items.has(id.key) === true,
      ) ||
      this.#text(op.path)?.holds(id) === true ||
      list?.items.has(id.key) === true ||
      list?.holdsKey(Ops.parent(op), id) === true
    );
  }

  readonly #holding: Holds = (row, index) => {
    const meta = this.#rows.meta(row);
    const by = this.#held.get(dot(meta.writer, meta.counter));
    const op = by?.ops[index];
    return by === undefined || op === undefined ? undefined : [by.frontier, op.form];
  };

  #lift(op: Op, row: number, stamp: number, landing: (() => void)[], listed: Set<string>): void {
    const rows = this.#rows;
    const work = this.work;
    const scope: Scope = { rows, lenses: this.#lenses, work };
    const form = op.form;
    const entries = (register: Register | undefined): void => {
      if (register === undefined) return;
      const taken = register.take(rows, row);
      landing.push(() => register.put(rows, taken));
    };
    if (form.kind === "place")
      for (const [offset, value] of form.values.entries()) {
        const fields = Values.object(value);
        if (fields === undefined) continue;
        const held = this.#containers.get(slot(child(op.path, { item: form.first.add(offset) })));
        if (held?.container.kind === "map")
          for (const key of Object.keys(fields)) entries(held.container.map.keys.get(key));
      }
    const key = slot(op.path);
    const container = this.#containers.get(key)?.container;
    if (container === undefined) return;
    switch (form.kind) {
      case "assign":
      case "unset":
        if (container.kind === "map") entries(container.map.keys.get(form.key));
        return;
      case "add":
      case "remove":
        if (container.kind === "set") entries(container.set.keys.get(Key.text(form.value)));
        return;
      case "cell":
      case "clear":
        if (container.kind === "cell") entries(container.cell);
        return;
      case "count":
        if (container.kind === "count") {
          const { count } = container;
          const taken = count.take(rows, row);
          landing.push(() => count.put(rows, taken));
        }
        return;
      case "mark":
        if (container.kind === "text") {
          const { text } = container;
          const taken = text.lift(rows, row, form.first, form.last, work);
          landing.push(() => text.land(rows, taken));
        }
        return;
      case "place":
      case "move":
        if (container.kind === "list" && !listed.has(key)) {
          listed.add(key);
          const { list } = container;
          const taken = list.unlog(row, stamp, scope);
          landing.push(() => list.restamp(row, taken, scope));
        }
        return;
      default:
    }
  }

  /** {@link FrontierLaw} */
  frontier(): Frontier {
    return this.#rows.frontier();
  }

  /** {@link Purged} */
  purge(floor: Frontier): void {
    this.#lenses.length = 0;
    const rows = this.#rows;
    const covered = (row: number): boolean => rows.covered(row, floor);
    for (const row of this.#reach.keys()) if (covered(row)) this.#reach.delete(row);
    for (const { container } of this.#containers.values())
      switch (container.kind) {
        case "text":
          container.text.blur();
          container.text.purge(covered);
          break;
        case "list":
          container.list.blur();
          container.list.purge(rows, covered);
          break;
        case "map":
          for (const register of container.map.keys.values()) register.purge(covered);
          break;
        case "set":
          for (const register of container.set.keys.values()) register.purge(covered);
          break;
        case "count":
          container.count.purge(covered);
          break;
        case "cell":
          container.cell.purge(covered);
          break;
      }
  }

  /** {@link Pending} */
  remove(writer: Writer, counter: number): void {
    const slotted = this.#rows.known(writer);
    if (slotted === undefined) return;
    const key = dot(slotted, counter);
    const held = this.#held.get(key);
    const at = this.#rows.find(writer, counter);
    if (at === undefined) {
      this.#leave(slotted, counter);
      return;
    }
    if (held === undefined) return mismatch("a row removed that was applied for good");
    this.#leave(slotted, counter);
    for (let undo = held.ops.length - 1; undo >= 0; undo--) {
      const op = held.ops[undo];
      if (op !== undefined && !this.#unput(op, at, undo))
        mismatch("a row removed under a row still held");
    }
    this.#forget(at);
  }

  /** {@link Depth} */
  #nests(ops: readonly Op[]): void {
    for (const op of ops) {
      const { form } = op;
      const items =
        form.kind === "place"
          ? form.values.map((_, at) => form.first.add(at))
          : form.kind === "move"
            ? [form.item]
            : [];
      const kind = Schema.at(this.kind, op.path);
      const held = this.#containers.get(slot(op.path))?.container;
      if (items.length === 0 || kind?.kind !== "tree" || held?.kind !== "list") continue;
      const base = this.#nesting(op.path);
      for (const item of items) {
        const level = base + 2 * held.list.level(item, this.work);
        const value = this.#item(
          Seen.all(),
          [held.list, kind.item],
          [new Map(), new Map()],
          [...op.path],
          item,
          Math.max(level - 1, 0),
        );
        if (level + nesting(value) > LIMITS.documentNesting) deep();
      }
    }
  }

  /** {@link Depth} */
  #nesting(path: Path): number {
    let depth = this.level;
    for (const [at, step] of path.entries()) {
      depth += 1;
      const held = this.#containers.get(slot(path.slice(0, at)))?.container;
      if ("item" in step && held?.kind === "list" && held.list.tree)
        depth += 2 * held.list.level(step.item, this.work);
    }
    return depth;
  }

  /** {@link Filter} */
  value(frontier: Frontier | undefined): Value {
    if (frontier !== undefined && this.#rows.below(frontier, undefined)) mismatch(BENEATH);
    const seen = frontier === undefined ? Seen.all() : this.#rows.seen(frontier, NONE);
    const [value = null] = this.#render(seen, this.kind, [], this.level - 1);
    if (this.level - 1 + nesting(value) > LIMITS.documentNesting) deep();
    return value;
  }

  #list(path: Path): List | undefined {
    const held = this.#containers.get(slot(path))?.container;
    return held?.kind === "list" ? held.list : undefined;
  }

  #under(path: Path, test: (list: List, item: Id) => boolean): boolean {
    return path.some((step, at) => {
      if (!("item" in step)) return false;
      const list = this.#list(path.slice(0, at));
      return list !== undefined && test(list, step.item);
    });
  }

  #text(path: Path): Text | undefined {
    const held = this.#containers.get(slot(path))?.container;
    return held?.kind === "text" ? held.text : undefined;
  }

  #admits(op: Op, held: boolean): boolean {
    try {
      this.#check(op, held);
      return true;
    } catch (error) {
      if (error instanceof EmbeddedInvariantError) return false;
      throw error;
    }
  }

  #check(op: Op, held = false): void {
    const kind = Schema.at(this.kind, op.path) ?? mismatch("a path the schema does not declare");
    for (const [at, step] of op.path.entries())
      if ("item" in step && this.#list(op.path.slice(0, at))?.items.has(step.item.key) !== true)
        mismatch("an item its list does not hold");
    const text = this.#text(op.path);
    const list = this.#list(op.path);
    const holds = (id: Id): boolean => text?.holds(id) === true;
    const fresh = (first: Id, length: number): boolean => {
      if (held) return true;
      if (Math.max(length, 1) - 1 > Number.MAX_SAFE_INTEGER - first.clock) return false;
      for (let offset = 0; offset < length; offset++) {
        const id = first.add(offset);
        if (holds(id) || (list !== undefined && !list.fresh(id))) return false;
      }
      return true;
    };
    const item = (id: Id): boolean => list?.items.has(id.key) === true;
    const tree = kind.kind === "tree";
    const key = (parent: Id | undefined, origin: Id | undefined): boolean =>
      origin === undefined || list?.holdsKey(parent, origin) === true;
    const placed = (
      parent: Id | undefined,
      [left, right]: readonly [Id | undefined, Id | undefined],
      side: Side,
    ): boolean =>
      (parent === undefined || (tree && item(parent))) &&
      (side === "right" || right !== undefined) &&
      key(parent, left) &&
      key(parent, right);
    const form: Form = op.form;
    const texts = kind.kind === "text" || kind.kind === "rich";
    const lists = kind.kind === "list" || kind.kind === "tree";
    let fits = false;
    switch (form.kind) {
      case "insert":
        fits =
          texts &&
          form.text.length > 0 &&
          fresh(form.first, Array.from(form.text).length) &&
          (form.side === "right" || form.right !== undefined) &&
          (form.left === undefined || holds(form.left)) &&
          (form.right === undefined || holds(form.right));
        break;
      case "delete":
        fits = texts && holds(form.first) && holds(form.last);
        break;
      case "mark":
        fits = kind.kind === "rich" && holds(form.first) && holds(form.last);
        break;
      case "place":
        fits =
          lists &&
          form.values.length > 0 &&
          fresh(form.first, form.values.length) &&
          placed(form.parent, [form.left, form.right], form.side) &&
          (Schema.item(kind)?.kind === "value" ||
            form.values.every((value) => Values.object(value) !== undefined));
        break;
      case "move":
        fits =
          lists &&
          item(form.item) &&
          fresh(form.key, 1) &&
          placed(form.parent, [form.left, form.right], form.side);
        break;
      case "retract":
        fits = lists && form.items.length > 0 && form.items.every(item);
        break;
      case "assign": {
        const field = kind.kind === "map" ? Schema.field(kind, form.key) : undefined;
        const empty = field === undefined ? undefined : Schema.empty(field);
        fits =
          kind.kind === "map" &&
          (field === undefined || (empty !== undefined && Values.equal(empty, form.value)));
        break;
      }
      case "unset":
        fits = kind.kind === "map";
        break;
      case "add":
      case "remove":
        fits = kind.kind === "set";
        break;
      case "count":
        fits = kind.kind === "count" && Number.isSafeInteger(form.diff);
        break;
      case "cell":
      case "clear":
        fits = kind.kind === "cell";
        break;
    }
    if (!fits) mismatch("an op whose ids or kind the field does not hold");
  }

  #container(path: Path): Container {
    const key = slot(path);
    const held = this.#containers.get(key);
    if (held !== undefined) return held.container;
    const kind = Schema.at(this.kind, path)?.kind;
    const container: Container =
      kind === "text" || kind === "rich"
        ? { kind: "text", text: new Text() }
        : kind === "list" || kind === "tree"
          ? { kind: "list", list: new List(kind === "tree") }
          : kind === "set"
            ? { kind: "set", set: new Members() }
            : kind === "count"
              ? { kind: "count", count: new Count() }
              : kind === "cell"
                ? { kind: "cell", cell: new Register() }
                : { kind: "map", map: new Mapping() };
    this.#containers.set(key, { path, container });
    return container;
  }

  #put(op: Op, seen: Seen, row: number, index: number, pending: boolean): void {
    const at = Schema.at(this.kind, op.path);
    const plain = (at === undefined ? undefined : Schema.item(at))?.kind === "value";
    const form = op.form;
    if (form.kind === "place" && !plain)
      for (const [offset, value] of form.values.entries()) {
        const fields = Values.object(value);
        if (fields === undefined) continue;
        const held = this.#container(child(op.path, { item: form.first.add(offset) }));
        if (held.kind !== "map") continue;
        for (const [key, field] of Object.entries(fields))
          if (field !== undefined) held.map.register(key).push(this.#rows, row, index, field);
      }
    const container = this.#container(op.path);
    const work = this.work;
    const rows = this.#rows;
    if (container.kind === "text" || container.kind === "list") {
      const key = slot(op.path);
      const paths = this.#reach.get(row);
      if (paths === undefined) this.#reach.set(row, [key]);
      else {
        let [low, high] = [0, paths.length];
        while (low < high) {
          const middle = (low + high) >>> 1;
          if ((paths[middle] ?? "") < key) low = middle + 1;
          else high = middle;
        }
        if (paths[low] !== key) paths.splice(low, 0, key);
      }
    }
    const scope: Scope = { rows, lenses: this.#lenses, work };
    switch (form.kind) {
      case "insert":
        if (container.kind === "text")
          container.text.insert(
            [form.left, form.right, form.side],
            form.first,
            form.text,
            [row, index],
            this.#holding,
            scope,
          );
        return;
      case "delete":
        if (container.kind === "text")
          container.text.delete(
            seen,
            [form.first, form.last],
            [row, index, pending],
            this.#holding,
            scope,
          );
        return;
      case "mark":
        if (container.kind === "text")
          container.text.mark(
            seen,
            [form.first, form.last],
            form.key,
            form.value,
            [row, index, pending],
            scope,
          );
        return;
      case "place":
        if (container.kind === "list")
          container.list.place(
            [form.parent, form.left, form.right, form.side],
            form.first,
            form.values.map(
              (value, offset) => [form.first.add(offset), true, plain ? value : undefined] as const,
            ),
            [row, index],
            scope,
          );
        return;
      case "move":
        if (container.kind === "list")
          container.list.place(
            [form.parent, form.left, form.right, form.side],
            form.key,
            [[form.item, false, undefined]],
            [row, index],
            scope,
          );
        return;
      case "retract":
        if (container.kind === "list") container.list.retract(form.items, row, scope);
        return;
      case "assign":
        if (container.kind === "map")
          container.map.register(form.key).push(rows, row, index, form.value);
        return;
      case "unset":
        if (container.kind === "map")
          container.map.register(form.key).push(rows, row, index, undefined);
        return;
      case "add":
        if (container.kind === "set")
          container.set.member(form.value).push(rows, row, index, form.value);
        return;
      case "remove":
        if (container.kind === "set")
          container.set.member(form.value).push(rows, row, index, undefined);
        return;
      case "count":
        if (container.kind === "count") container.count.push(rows, row, index, form.diff);
        return;
      case "cell":
        if (container.kind === "cell") container.cell.push(rows, row, index, form.value);
        return;
      case "clear":
        if (container.kind === "cell") container.cell.push(rows, row, index, undefined);
        return;
    }
  }

  #unput(op: Op, row: number, index: number): boolean {
    const form = op.form;
    const rows = this.#rows;
    if (form.kind === "place")
      for (let offset = 0; offset < form.values.length; offset++) {
        const path = child(op.path, { item: form.first.add(offset) });
        const held = this.#containers.get(slot(path))?.container;
        if (held?.kind === "map")
          for (const [key, register] of held.map.keys) {
            register.drop(rows, row, index);
            if (register.empty) held.map.keys.delete(key);
          }
        this.#vacate(path);
      }
    const container = this.#containers.get(slot(op.path))?.container;
    if (container === undefined) return true;
    const work = this.work;
    const scope: Scope = { rows, lenses: this.#lenses, work };
    let undone = true;
    switch (form.kind) {
      case "insert":
        if (container.kind === "text")
          undone = container.text.uninsert(form.first, Array.from(form.text).length, work);
        break;
      case "delete":
        if (container.kind === "text") container.text.undelete([row, index], this.#holding, scope);
        break;
      case "mark":
        if (container.kind === "text") container.text.unmark(rows, [row, index], work);
        break;
      case "place":
        if (container.kind === "list")
          for (let offset = form.values.length - 1; offset >= 0 && undone; offset--)
            undone = container.list.unplace(form.first.add(offset), [row, index], true, scope);
        break;
      case "move":
        if (container.kind === "list")
          undone = container.list.unplace(form.key, [row, index], false, scope);
        break;
      case "retract":
        if (container.kind === "list") container.list.unretract(form.items, row, scope);
        break;
      case "assign":
      case "unset":
        if (container.kind === "map") container.map.drop(rows, form.key, row, index);
        break;
      case "add":
      case "remove":
        if (container.kind === "set") container.set.drop(rows, form.value, row, index);
        break;
      case "count":
        if (container.kind === "count") container.count.drop(rows, row, index);
        break;
      case "cell":
      case "clear":
        if (container.kind === "cell") container.cell.drop(rows, row, index);
        break;
    }
    this.#vacate(op.path);
    return undone;
  }

  #vacate(path: Path): void {
    const key = slot(path);
    const held = this.#containers.get(key)?.container;
    if (held === undefined) return;
    const empty =
      held.kind === "text"
        ? held.text.pos.length === 0
        : held.kind === "list"
          ? held.list.length === 0 && held.list.items.size === 0
          : held.kind === "map"
            ? held.map.keys.size === 0 && !held.map.collapsed
            : held.kind === "set"
              ? held.set.keys.size === 0 && !held.set.collapsed
              : held.kind === "count"
                ? held.count.empty
                : held.cell.empty;
    if (empty) this.#containers.delete(key);
  }

  #resolve(
    edit: Edit,
    [seen, lens]: readonly [Seen, number | undefined],
    minter: Writer,
    mint: { clock: number },
  ): Op {
    const held = this.#containers.get(slot(edit.path))?.container;
    const text = held?.kind === "text" ? held.text : undefined;
    const list = held?.kind === "list" ? held.list : undefined;
    const rows = this.#rows;
    const work = this.work;
    const missing = (): never => mismatch("an edit past what its view holds");
    const scalar = (rank: number): Id => {
      if (rank < 0 || text === undefined) return missing();
      const node = text.at(lens, rank, work);
      return node === undefined ? missing() : text.id(node);
    };
    const minted = (length: number): Id => {
      // A sum past 2^53 rounds, so the bound is checked by a difference that is exact.
      if (length > Number.MAX_SAFE_INTEGER + 1 - mint.clock) exhausted();
      const first = new Id(minter, mint.clock);
      mint.clock += length;
      return first;
    };
    const change = edit.change;
    let form: Form;
    switch (change.kind) {
      case "insert": {
        const [left, right, side] =
          text === undefined
            ? change.rank === 0
              ? ([undefined, undefined, "right"] as const)
              : missing()
            : (text.origin(rows, [seen, lens], change.rank, work) ?? missing());
        form = {
          kind: "insert",
          left,
          right,
          side,
          first: minted(Array.from(change.text).length),
          text: change.text,
        };
        break;
      }
      case "delete":
        form = {
          kind: "delete",
          first: scalar(change.rank),
          last: scalar(change.rank + change.len - 1),
        };
        break;
      case "mark":
        form = {
          kind: "mark",
          first: scalar(change.from),
          last: scalar(change.to - 1),
          key: change.key,
          value: change.value,
        };
        break;
      case "place": {
        const [left, right, side] =
          list === undefined
            ? change.rank === 0
              ? ([undefined, undefined, "right"] as const)
              : missing()
            : (list.origin(rows, [seen, lens], [change.parent, change.rank, undefined], work) ??
              missing());
        form = {
          kind: "place",
          parent: change.parent,
          left,
          right,
          side,
          first: minted(change.values.length),
          values: change.values,
        };
        break;
      }
      case "retract":
        form = { kind: "retract", items: [change.id] };
        break;
      case "move": {
        const [left, right, side] =
          list?.origin(rows, [seen, lens], [change.to, change.rank, change.id], work) ?? missing();
        form = {
          kind: "move",
          item: change.id,
          key: minted(1),
          parent: change.to,
          left,
          right,
          side,
        };
        break;
      }
      case "assign":
        form = { kind: "assign", key: change.key, value: change.value };
        break;
      case "unset":
        form = { kind: "unset", key: change.key };
        break;
      case "add":
        form = { kind: "add", value: change.value };
        break;
      case "remove":
        form = { kind: "remove", value: change.value };
        break;
      case "count":
        form = { kind: "count", diff: change.delta };
        break;
      case "cell":
        form = { kind: "cell", value: change.value };
        break;
      case "clear":
        form = { kind: "clear" };
        break;
    }
    return { path: edit.path, form };
  }

  get slots(): readonly [number, number, number, number] {
    const [rows, live] = this.#rows.slots;
    let [nodes, held] = [0, 0];
    for (const { container } of this.#containers.values()) {
      const [all, used] =
        container.kind === "text"
          ? container.text.pos.slots
          : container.kind === "list"
            ? container.list.slots
            : [0, 0];
      nodes += all;
      held += used;
    }
    return [nodes, held, rows, live];
  }

  #sorted(): Held[] {
    return [...this.#containers.values()].sort((a, b) => order(a.path, b.path));
  }

  walk(path: Path, parent: Id | undefined): Placed[] {
    const held = this.#containers.get(slot(path))?.container;
    if (held?.kind === "text") return held.text.pos.placed;
    return held?.kind === "list" ? held.list.placed(parent) : [];
  }

  shape(): Uint8Array {
    const rows = this.#rows;
    const dot = (out: Bytes, row: number): void => {
      const [writer, counter] = rows.dot(row);
      out.raw(writer.bytes);
      out.count(counter);
    };
    return Bytes.encode((out) => {
      for (const { path, container } of this.#sorted()) {
        writePath(out, path, new Writers());
        out.bytes(
          Bytes.encode((piece) => {
            switch (container.kind) {
              case "text":
                container.text.shape(rows, piece);
                return;
              case "list":
                container.list.shape(rows, piece, dot);
                return;
              case "map":
                for (const [key, register] of container.map.sorted) {
                  piece.str(key);
                  entries(rows, register, piece);
                }
                return;
              case "set":
                for (const [key, register] of container.set.sorted) {
                  piece.bytes(Hex.decode(key) ?? mismatch("a member's key"));
                  entries(rows, register, piece);
                }
                return;
              case "cell":
                entries(rows, container.cell, piece);
                return;
              case "count": {
                const sorted = container.count.entries
                  .map(([row, at, diff]) => [rows.dot(row), at, diff] as const)
                  .sort(([[one, ac], ai], [[other, bc], bi]) =>
                    one.hex !== other.hex ? (one.hex < other.hex ? -1 : 1) : ac - bc || ai - bi,
                  );
                for (const [[writer, counter], at, diff] of sorted) {
                  piece.raw(writer.bytes);
                  piece.count(counter);
                  piece.u32(at);
                  piece.i64(diff);
                }
                return;
              }
            }
          }),
        );
      }
    });
  }

  /** {@link Unwritten} */
  #render(
    seen: Seen,
    kind: Kind,
    path: Step[],
    depth: number,
  ): readonly [Value | undefined, boolean] {
    const [value, reached] = this.#rendered(seen, kind, path, depth);
    return value !== undefined && this.#omitted(seen, kind, path, value)
      ? [undefined, reached]
      : [value, reached];
  }

  /** {@link Omitted}, {@link Removed} */
  #omitted(seen: Seen, kind: Kind, path: Step[], value: Value): boolean {
    const best = this.#register(path)?.best(this.#rows, seen, this.work);
    if (best === undefined || best.value !== undefined) return false;
    const empty = Schema.empty(kind);
    return empty !== undefined && Values.equal(value, empty);
  }

  #register(path: Step[]): Register | undefined {
    const last = path.at(-1);
    if (last === undefined) {
      const held = this.#containers.get(slot(Schema.presence))?.container;
      return held?.kind === "cell" ? held.cell : undefined;
    }
    if (!("key" in last)) return undefined;
    const parent = this.#containers.get(slot(path.slice(0, -1)))?.container;
    return parent?.kind === "map" ? parent.map.keys.get(last.key) : undefined;
  }

  #rendered(
    seen: Seen,
    kind: Kind,
    path: Step[],
    depth: number,
  ): readonly [Value | undefined, boolean] {
    if (depth > LIMITS.documentNesting) deep();
    const held = this.#containers.get(slot(path))?.container;
    const rows = this.#rows;
    const last = path.at(-1);
    const field = last !== undefined && "key" in last;
    if (field && kind.kind !== "map" && !View.reached(held, rows, seen, this.work))
      return [undefined, false];
    switch (kind.kind) {
      case "text":
      case "rich":
        return [
          (held?.kind === "text" ? held.text : new Text()).value(
            rows,
            seen,
            kind.kind === "rich",
            this.work,
          ),
          true,
        ];
      case "count":
        return [held?.kind === "count" ? held.count.value(rows, seen, this.work) : 0, true];
      case "cell": {
        const value = held?.kind === "cell" ? held.cell.value(rows, seen, this.work) : undefined;
        return [value ?? (path.length === 0 ? null : undefined), true];
      }
      case "set":
        return [held?.kind === "set" ? held.set.members(rows, seen, this.work) : [], true];
      case "map": {
        const out: { [key: string]: Value } = {};
        if (held?.kind === "map") held.map.plain(rows, seen, this.work, out);
        let nested = false;
        for (const [name, each] of kind.fields) {
          path.push({ key: name });
          const [value, reached] = this.#render(seen, each, path, depth + 1);
          path.pop();
          nested ||= reached;
          if (value !== undefined) out[name] = value;
        }
        if (
          field &&
          Object.keys(out).length === 0 &&
          !nested &&
          !View.reached(held, rows, seen, this.work)
        )
          return [undefined, false];
        return [out, true];
      }
      case "list":
      case "tree": {
        if (held?.kind !== "list") return [[], true];
        const overlay = held.list.overlay(rows, seen, this.work);
        return [
          this.#items(seen, [held.list, kind.item], overlay, new Map(), path, undefined, depth + 1),
          true,
        ];
      }
      case "value":
        return [null, true];
    }
  }

  #items(
    seen: Seen,
    [list, each]: readonly [List, Kind],
    overlay: Overlay,
    memo: Map<string, boolean>,
    path: Step[],
    parent: Id | undefined,
    depth: number,
  ): Value[] {
    if (depth > LIMITS.documentNesting) deep();
    const ids: Id[] = [];
    list.rendered(this.#rows, seen, overlay, parent, memo, this.work, (item) => {
      ids.push(item);
      return true;
    });
    return ids.map((id) => this.#item(seen, [list, each], [overlay, memo], path, id, depth));
  }

  #item(
    seen: Seen,
    [list, each]: readonly [List, Kind],
    [overlay, memo]: readonly [Overlay, Map<string, boolean>],
    path: Step[],
    id: Id,
    depth: number,
  ): Value {
    if (each.kind === "value") return list.items.get(id.key)?.[1].value ?? null;
    path.push({ item: id });
    const [rendered] = this.#render(seen, each, path, depth + 1);
    path.pop();
    const value = rendered ?? null;
    const children = list.tree
      ? this.#items(seen, [list, each], overlay, memo, path, id, depth + 2)
      : undefined;
    const fields = Values.object(value);
    if (fields === undefined) return value;
    const object: { [key: string]: Value } = {};
    for (const [key, field] of Object.entries(fields)) if (field !== undefined) object[key] = field;
    object._id = id.text;
    if (children !== undefined) object.children = children;
    return object;
  }
}
