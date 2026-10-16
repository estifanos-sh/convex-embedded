import type { Value } from "convex/values";
import { decodeEntry, decodeResolved } from "../../sequence/op";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Id, Writer } from "../../sequence/id";
import type { Override } from "../../sequence/v2/frame";
import { Collect } from "../../sequence/v2/collect";
import { FOLD } from "../../sequence/v2/integrate";
import type { Edit } from "../../sequence/v2/ops";
import { CAP, Child, Order, OrderPage } from "../../sequence/v2/order";
import type { Run } from "../../sequence/v2/run";
import { Key, Memory, Position } from "../../sequence/v2/store";
import { Lazy, Summary } from "../../sequence/v2/summary";
import { Tag } from "../../sequence/v2/tag";
import { type Mark, type Roots as Tops2, Text } from "../../sequence/v2/text";
import type { Doc, QueryCtx } from "../server";
import { Ancestry } from "./ancestry";
import { Bytes as Buffers } from "./bytes";
import { Log } from "./log";
import { Store } from "./store";
import { Tops } from "./tops";
import type { Held } from "./tracks";

/** A record of the writer, as a branch folds it: its counter, base and edits. */
export interface Folded {
  readonly counter: number;
  readonly base: number;
  /** Its floor: its own overrides at or below it stand out of its frame. */
  readonly pin: number;
  readonly edits: readonly Edit[];
  /** A writer the branch's writer succeeded by a reclaim, which placed it past the base. */
  readonly writer?: Writer;
}

/** A mark as a rich text renders it. */
export interface Rendered {
  readonly from: number;
  readonly to: number;
  readonly key: string;
  readonly value: Value;
}

/** A fold cursor a read resumes from: the records it folded, and its text, opened when read. */
export interface Cursor<D extends QueryCtx["db"] = QueryCtx["db"]> {
  readonly key: string;
  readonly folded: number;
  open(): Promise<{ text: Text; store: Store<D> }>;
}

/**
 * A writer's branch of a text (architecture v2 §2.1): `B(r) = C_w(S) ⊕ fold(O)`. `C_w(S)` is the
 * newest version at or below S, its pages read whole (the handler reads the whole value), then the
 * entries of S's batch through S: the writer's own placed as it placed them, so they keep their
 * overrides, and every other writer's applied. `O` is the writer's records the branch lacks, each
 * placed as its own in counter order past every entry (`FOLD`), so a record is known to every
 * later one. Nothing recurses: no record is replayed at its own base.
 */
export class Branch<D extends QueryCtx["db"] = QueryCtx["db"]> {
  /** The last branch read, which a later batch-mate's read at the same base folds on from. */
  #held:
    | {
        base: number;
        cursor: string | undefined;
        folded: number;
        text: Text;
        store: Store<D>;
        /** The writers it succeeded, and whether their runs are its own yet. */
        ancestors: readonly Writer[];
        moved: boolean;
      }
    | undefined;

  constructor(
    private readonly db: D,
    readonly field: string,
    /** The fold space its nodes are written to, over the shared tree, when a cursor is written. */
    private readonly space?: string,
  ) {}

  /**
   * `B` at `base` with `folds`, the writer's records the branch lacks, in counter order: its text
   * and its frame. A read at the base the last read stood on, folding on from it, folds only the
   * records past those it folded.
   */
  async read(
    writer: Writer,
    base: number,
    folds: readonly Folded[],
    cursor?: Cursor<D>,
  ): Promise<{
    readonly text: string;
    readonly frame: Uint8Array;
    readonly marks: Rendered[] | undefined;
  }> {
    const { text } = await this.branch(writer, base, folds, cursor);
    return { text: text.render(), frame: Branch.frame(text.order), marks: Branch.marks(text) };
  }

  /**
   * The branch `read` answers: from `cursor` when given (the writer's records it folded first),
   * else canonical at `base`, then `folds` folded on, each at its own floor.
   */
  async branch(
    writer: Writer,
    base: number,
    folds: readonly Folded[],
    cursor?: Cursor<D>,
  ): Promise<{ readonly text: Text; readonly store: Store<D> }> {
    let held = this.#held;
    const start = cursor?.folded ?? 0;
    if (
      held === undefined ||
      held.base !== base ||
      held.cursor !== cursor?.key ||
      held.folded > start + folds.length
    ) {
      const opened =
        cursor === undefined
          ? await this.canonical(writer, base, this.space)
          : { ...(await cursor.open()), ancestors: [] };
      held = { base, cursor: cursor?.key, folded: start, moved: false, ...opened };
      this.#held = held;
    }
    for (; held.folded < start + folds.length; held.folded++) {
      const folded = folds[held.folded - start] as Folded;
      if (folded.writer === undefined) Branch.#move(held, writer);
      Branch.fold(held.text, folded.writer ?? writer, folded, held.folded);
    }
    Branch.#move(held, writer);
    return held;
  }

  /**
   * A reclaimed writer's runs, overrides and marks become its successor's own (§3.5), once the
   * records it placed past the base are folded as its own.
   */
  static #move(
    this: void,
    held: { text: Text; ancestors: readonly Writer[]; moved: boolean },
    writer: Writer,
  ): void {
    if (held.moved) return;
    held.moved = true;
    for (const ancestor of held.ancestors) held.text.reattribute(ancestor, writer);
  }

  /** A rich text's marks as it renders them, `{ from, to, key, value }` by `from`; none for a plain one. */
  static marks(this: void, text: Text): Rendered[] | undefined {
    return text.rich
      ?.render(text.order)
      .map(([from, to, key, value]) => ({ from, to, key, value }));
  }

  /** The writer's records `counters` as their rows hold them, one range a run of counters. */
  async folds(writer: Writer, counters: readonly number[]): Promise<Folded[]> {
    const out: Folded[] = [];
    const sorted = [...counters].sort((a, b) => a - b);
    for (let at = 0; at < sorted.length;) {
      const low = sorted[at] as number;
      let high = low;
      while (sorted[at + 1] === high + 1) high = sorted[++at] as number;
      at++;
      for await (const row of this.db
        .query("records")
        .withIndex("by_hex_and_counter_and_field", (q) =>
          q.eq("hex", writer.hex).gte("counter", low).lte("counter", high),
        ))
        if (row.field === this.field)
          out.push({
            counter: row.counter,
            base: row.base,
            pin: row.pin ?? row.base,
            edits: decodeResolved(Buffers.of(row.changes)),
          });
    }
    return out;
  }

  /** The writer's own runs' overrides and FIX 4 marks, as the order's runs carry them. */
  static tracks(this: void, order: Order): { overrides: Override[]; marks: Mark[] } {
    const overrides: Override[] = [];
    const spans = new Map<string, { writer: Writer; seq: number; first: Id; last: Id }>();
    for (const run of order.runs()) {
      const under = run.under;
      if (under !== undefined)
        overrides.push({
          writer: run.author,
          first: run.first,
          under,
          placed: run.placed,
          pin: run.extra?.pin ?? 0,
        });
      for (const [writer, seq] of run.authored) {
        const key = `${writer.hex}:${seq}`;
        const held = spans.get(key);
        if (held === undefined) spans.set(key, { writer, seq, first: run.first, last: run.last });
        else held.last = run.last;
      }
    }
    return { overrides, marks: [...spans.values()] };
  }

  /** The text whose version is `roots`, its pages read through `store`, with its overrides and marks. */
  static async open(
    this: void,
    store: Store,
    roots: Tops2,
    held: Held,
    rich: boolean,
  ): Promise<Text> {
    const text = Text.open(0, roots, [...held.overrides], [...held.marks], rich);
    let level = Store.tops(roots);
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => store.fetch(key)));
      pages.forEach((page, at) => text.load(page, level[at] as Key));
      level = pages.flatMap(Store.children);
    }
    return text;
  }

  /**
   * `C_w(seq)`: canonical at `seq` with the writer's overrides, read through a store of the shared
   * tree, or of `space` over it (a fold's), and the writers it succeeded, whose entries it placed as
   * their own and whose runs `branch` makes its own.
   */
  async canonical(
    writer: Writer,
    seq: number,
    space?: string,
  ): Promise<{ text: Text; store: Store<D>; ancestors: readonly Writer[] }> {
    const version = await new Tops(this.db, this.field).at(seq);
    const store =
      space === undefined
        ? new Store(this.db, this.field, "", version.seq)
        : new Store(this.db, this.field, space, version.seq, "");
    const text = await Branch.open(store, version.roots, version.held, version.rich);
    const ancestors = await new Ancestry(this.db).of(writer);
    for (const row of await new Log(this.db, this.field).rows(version.seq, seq))
      Branch.step(text, writer, row, ancestors);
    return { text, store, ancestors };
  }

  /** One logged entry, as the writer's branch takes it: placed when its own, applied otherwise. */
  static step(
    this: void,
    text: Text,
    writer: Writer,
    row: Doc<"logPages">["rows"][number],
    ancestors: readonly Writer[] = [],
  ): void {
    const entry = decodeEntry(Buffers.of(row.entry));
    const owner = entry.headOf?.writer ?? entry.writer;
    // A reclaimed writer's entries are placed as its own, then re-attributed with its runs.
    const own = owner.equals(writer) || ancestors.some((ancestor) => ancestor.equals(owner));
    if (own && row.changes !== undefined) {
      const op = { next: 0 };
      for (const edit of decodeResolved(Buffers.of(row.changes)))
        if (edit.form.kind === "text" || edit.form.kind === "mark")
          text.place(
            edit.form,
            {
              writer: owner,
              base: row.base,
              pin: row.pin ?? row.base,
              seq: entry.seq,
              own: true,
              names: false,
            },
            op,
          );
      return;
    }
    entry.resolved.forEach((op, index) => {
      if (op.form.kind === "drop")
        for (const [first, len] of op.form.runs) Collect.drop(text.order, first, len, entry.seq);
      if (op.form.kind === "text" || op.form.kind === "mark")
        text.apply(op.form, new Tag(entry.seq, index), entry.headOf?.writer);
    });
  }

  /** Fold the writer's record `folded`, the `at`-th of its `O`, onto `text`. */
  static fold(this: void, text: Text, writer: Writer, folded: Folded, at: number): void {
    const op = { next: 0 };
    for (const edit of folded.edits)
      if (edit.form.kind === "text" || edit.form.kind === "mark")
        text.place(
          edit.form,
          {
            writer,
            base: folded.base,
            pin: folded.pin,
            seq: FOLD + at,
            own: true,
            names: false,
          },
          op,
        );
  }

  /**
   * B's order as the token's frame carries it: its runs in leaf pages under branch pages, every
   * page in the engine's codec. `opt(key summary lazy) count lp(page)*`.
   */
  static frame(this: void, order: Order): Uint8Array {
    const memory = new Memory();
    const runs = order.runs();
    let level: Child[] = [];
    for (let at = 0; at < runs.length; at += CAP) {
      const held = runs.slice(at, at + CAP);
      const first = (held[0] as Run).first;
      const page = new OrderPage(new Position("order", 0, 0, first.bytes), undefined, {
        kind: "leaf",
        runs: held,
      });
      const summary = Summary.sum(held.map((run) => Summary.of(run)));
      level.push(new Child(memory.write(page), summary, new Lazy()));
    }
    for (let height = 1; level.length > 1 || height === 1; height++) {
      if (level.length === 0) break;
      const next: Child[] = [];
      for (let at = 0; at < level.length; at += CAP) {
        const children = level.slice(at, at + CAP);
        const anchor = (children[0] as Child).key.position.anchor;
        const page = new OrderPage(new Position("order", 0, height, anchor), undefined, {
          kind: "branch",
          children,
        });
        const summary = Summary.sum(children.map((child) => child.summary));
        next.push(new Child(memory.write(page), summary, new Lazy()));
      }
      level = next;
    }
    const top = level[0];
    const pages: Uint8Array[] = [];
    const stack = top === undefined ? [] : [top.key];
    for (;;) {
      const key = stack.pop();
      if (key === undefined) break;
      const page = memory.read(key);
      for (const child of Store.children(page)) stack.push(child);
      pages.push(page.encode());
    }
    return Bytes.encode((out) => {
      if (top === undefined) out.byte(0);
      else {
        out.byte(1);
        top.key.write(out);
        top.summary.write(out);
        top.lazy.write(out);
      }
      out.count(pages.length);
      for (const page of pages) out.bytes(page);
    });
  }

  /** The order a frame carries. */
  static order(this: void, frame: Uint8Array): Order {
    const reader = new Reader(frame);
    const top =
      reader.tag(2) === 0
        ? undefined
        : new Child(Key.read(reader), Summary.read(reader), Lazy.read(reader));
    const order = Order.open(0, top);
    // The frame holds its pages parent first, each at its position as `frame` wrote it.
    const count = reader.count();
    for (let at = 0; at < count; at++) {
      const page = OrderPage.decode(reader.bytes().slice());
      order.load(page, new Key(page.position, 0));
    }
    reader.finish();
    return order;
  }
}
