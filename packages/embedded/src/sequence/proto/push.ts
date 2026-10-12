/**
 * The deployment's push of one text record under model A (protocol §2.2, §4.2, §4.4): the
 * handler reads the record's base `B` (canonical(S) and the replica's own entries past S), the
 * push compiles the handler's write `W` against that same `B`, merges the record's changes when
 * the compile reproduces them byte for byte and the run's compile under the deployment's writer
 * otherwise (Head), and emits the canonical entry: its ops at the head, each with the ids it
 * expects and mints, read from and applied to the visible tree (`pages.ts`) at the cost of the
 * pages they touch.
 *
 * When no other writer's entry stands past `S`, `B` is the head's text and the push reads no log.
 * Otherwise the walker reads the canonical history as one writer's branch sees it (§4.4): every
 * other writer's entry is its canonical ops, applied in seq order on the prefix before it, and
 * only this writer's own entries keep the bases they were authored against.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { type Entries, type Entry as GraphEntry, History } from "../history";
import type { Edit, Run as LogRun } from "../log";
import type { Source } from "../source";
import { type Out, Walker } from "../walker";
import { Diff } from "./diff";
import { Scalar, Writer } from "./id";
import { type Change, Entry, type Op, Record } from "./op";
import { Bytes, Read } from "./codec";
import { Delta, scalars } from "./delta";
import type { Tree } from "./pages";
import { Run } from "./visible";

/** A scalar the walker places: its character and its id. */
export interface Element {
  readonly ch: string;
  readonly id: Scalar;
}

/** One canonical entry as the log keeps it. */
export interface Logged {
  readonly seq: number;
  /** The canonical seq the entry's changes were authored against. */
  readonly base: number;
  readonly writer: Uint8Array;
  readonly counter: number;
  /**
   * The changes as authored, against canonical(base) and the writer's own entries past it, kept
   * only where they are not the entry's ops: a record merged at the head authored exactly those.
   */
  readonly changes?: Uint8Array | undefined;
  /** The text the authored changes' deletes removed, kept only where it is not `erased`. */
  readonly removed?: string | undefined;
  /** The canonical entry: its ops at the prefix before it, with ids. */
  readonly entry: Uint8Array;
  /** The text the canonical ops' deletes removed, in order. */
  readonly erased: string;
  /** The visible length after this entry. */
  readonly length: number;
}

/** What a commit writes: its outcome, the log row, and its change to the head's text. */
export interface Committed {
  readonly merged: boolean;
  /** The deployment writer's clocks a Head outcome minted. */
  readonly minted: number;
  readonly entry: Entry;
  readonly logged: Logged;
  readonly delta: Delta;
}

/** The log a push reads when another writer's entry stands past its record's base. */
export interface Branch {
  /** canonical(floor − 1)'s visible length: the placeholder every loaded entry stands on. */
  readonly length: number;
  /** The log from `floor` through the head. */
  readonly logged: readonly Logged[];
  readonly floor: number;
}

/**
 * A branch as `prepare` hands it to `commit` beside `B`: the log rows the render read, so the
 * merge reads them once (finding 22).
 */
export class Handoff {
  static encode(branch: Branch): Uint8Array {
    const out = new Bytes();
    out.u64(branch.length);
    out.u64(branch.floor);
    out.u64(branch.logged.length);
    for (const row of branch.logged) {
      out.u64(row.seq);
      out.u64(row.base);
      out.bytes(row.writer);
      out.u64(row.counter);
      Handoff.#optional(out, row.changes);
      Handoff.#optional(out, row.removed === undefined ? undefined : encoder.encode(row.removed));
      out.bytes(row.entry);
      out.str(row.erased);
      out.u64(row.length);
    }
    return out.finish();
  }

  static decode(bytes: Uint8Array): Branch {
    const read = new Read(bytes);
    const length = read.u64();
    const floor = read.u64();
    const logged: Logged[] = [];
    for (let count = read.u64(), at = 0; at < count; at++) {
      const seq = read.u64();
      const base = read.u64();
      const writer = read.bytes();
      const counter = read.u64();
      const changes = read.byte() === 1 ? read.bytes() : undefined;
      const removed = read.byte() === 1 ? decoder.decode(read.bytes()) : undefined;
      logged.push({
        seq,
        base,
        writer,
        counter,
        changes,
        removed,
        entry: read.bytes(),
        erased: read.str(),
        length: read.u64(),
      });
    }
    read.finish();
    return { length, floor, logged };
  }

  static #optional(out: Bytes, value: Uint8Array | undefined): void {
    if (value === undefined) out.byte(0);
    else {
      out.byte(1);
      out.bytes(value);
    }
  }
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const unknown = new Scalar(new Writer(new Uint8Array(17)), 0);

/** Each insert's first scalar when `changes` mint their writer's clock from `first`, in order. */
function minting(first: Scalar, changes: readonly Change[]): (insert: number) => Scalar {
  const firsts: Scalar[] = [];
  let next = first;
  for (const change of changes)
    if (change.kind === "insert") {
      firsts.push(next);
      next = next.add(scalars(change.text));
    }
  return (insert) => firsts[insert] ?? unknown;
}

/** Changes as the walker's edits, each insert's scalars from `ids`, each delete's from `removed`. */
function edits(
  changes: readonly Change[],
  removed: string,
  ids: (insert: number) => Scalar,
): Edit<Element>[] {
  const out: Edit<Element>[] = [];
  const text = Array.from(removed);
  let taken = 0;
  let inserts = 0;
  for (const change of changes) {
    if (change.kind === "delete") {
      const content = text.slice(taken, taken + change.len).map((ch) => ({ ch, id: unknown }));
      taken += change.len;
      out.push({ kind: "delete", pos: change.rank, len: change.len, forward: true, content });
    } else {
      const first = ids(inserts++);
      out.push({
        kind: "insert",
        pos: change.rank,
        content: Array.from(change.text, (ch, at) => ({ ch, id: first.add(at) })),
      });
    }
  }
  return out;
}

const size = (edit: Edit<Element>): number =>
  edit.kind === "insert" ? edit.content.length : edit.len;

/**
 * The history one writer's branch reads: events numbered from the first loaded entry, which
 * stands on the placeholder for canonical(floor − 1).
 */
export class Logs implements Source<Element>, Entries {
  readonly #entries: GraphEntry[] = [];
  readonly #runs: LogRun<Element>[] = [];
  readonly #history = new History(this);
  /** Each loaded seq's canonical frontier after it. */
  readonly #after = new Map<number, readonly number[]>();
  /** This writer's own entries: their seq and last event. */
  readonly #own: [seq: number, last: number][] = [];
  #next = 0;
  #frontier: readonly number[] = [];

  constructor(
    readonly writer: string,
    readonly floor: number,
    logged: readonly Logged[],
  ) {
    for (const entry of logged) this.#entry(entry);
  }

  get entries(): Entries {
    return this;
  }

  get next(): number {
    return this.#next;
  }

  get frontier(): readonly number[] {
    return this.#frontier;
  }

  /** canonical(seq) and this writer's own entries past it. */
  version(seq: number): readonly number[] {
    const own = this.#own.filter(([at]) => at > seq).map(([, last]) => last);
    return this.#history.dominators([...this.#at(seq), ...own]);
  }

  #at(seq: number): readonly number[] {
    return seq < this.floor ? [] : (this.#after.get(seq) ?? []);
  }

  #entry(logged: Logged): void {
    let last: number | undefined;
    if (new Writer(logged.writer).hex === this.writer) {
      const ops = Entry.decode(logged.entry).ops;
      const changes =
        logged.changes === undefined ? Push.changes(ops) : Record.parse(logged.changes);
      // A merged record's every inserted scalar is in its canonical ops, however the merge split
      // them, so the least of their clocks is the record's own.
      const clock = Math.min(
        ...ops.flatMap((op) => (op.kind === "insert" ? [op.first.clock] : [])),
      );
      last = this.add(
        this.version(logged.base),
        edits(
          changes,
          logged.removed ?? logged.erased,
          minting(new Scalar(new Writer(logged.writer), clock), changes),
        ),
      );
      if (last !== undefined) this.#own.push([logged.seq, last]);
    } else {
      const entry = Entry.decode(logged.entry);
      const firsts = entry.ops.flatMap((op) => (op.kind === "insert" ? [op.first] : []));
      const changes = Push.changes(entry.ops);
      last = this.add(
        this.#frontier,
        edits(changes, logged.erased, (insert) => firsts[insert] ?? unknown),
      );
    }
    if (last !== undefined) this.#frontier = this.#history.dominators([...this.#frontier, last]);
    this.#after.set(logged.seq, this.#frontier);
  }

  /** Append edits, the first standing on `parents`; answers the last event. */
  add(parents: readonly number[], edits: readonly Edit<Element>[]): number | undefined {
    let standing = parents;
    let last: number | undefined;
    for (const edit of edits) {
      const len = size(edit);
      if (len === 0) continue;
      const start = this.#next;
      this.#entries.push({ start, end: start + len, parents: standing });
      this.#runs.push({ start, edit });
      this.#next = start + len;
      last = start + len - 1;
      standing = [last];
    }
    return last;
  }

  #index(version: number): number {
    let low = 0;
    let high = this.#entries.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((this.#entries[middle] as GraphEntry).end <= version) low = middle + 1;
      else high = middle;
    }
    return Math.min(low, this.#entries.length - 1);
  }

  entry(version: number): GraphEntry {
    return this.#entries[this.#index(version)] as GraphEntry;
  }

  run(version: number): LogRun<Element> {
    return this.#runs[this.#index(version)] as LogRun<Element>;
  }

  ranksBefore(a: number, b: number): boolean {
    return a < b;
  }
}

export class Push {
  readonly #logs: Logs | undefined;
  readonly #length: number;

  constructor(
    readonly tree: Tree,
    /** The head's seq. */
    readonly seq: number,
    readonly writer: Uint8Array,
    branch: Branch | undefined,
    /** The deployment writer's next clock in this field, which a Head outcome mints from. */
    readonly clock = 0,
  ) {
    this.#logs =
      branch === undefined
        ? undefined
        : new Logs(new Writer(writer).hex, branch.floor, branch.logged);
    this.#length = branch?.length ?? 0;
  }

  /** The seq a push of a record on `base` loads from, given the entries past `base`. */
  static floor(writer: Uint8Array, base: number, past: readonly Logged[]): number {
    const hex = new Writer(writer).hex;
    let floor = base;
    for (const entry of past)
      if (new Writer(entry.writer).hex === hex) floor = Math.min(floor, entry.base);
    return floor + 1;
  }

  /** How many scalars an entry adds to the visible length. */
  static grows(logged: Logged): number {
    let grows = 0;
    for (const op of Entry.decode(logged.entry).ops)
      grows += op.kind === "delete" ? -op.len : scalars(op.text);
    return grows;
  }

  static changes(ops: readonly Op[]): Change[] {
    return ops.map((op) =>
      op.kind === "delete"
        ? { kind: "delete", rank: op.rank, len: op.len }
        : { kind: "insert", rank: op.rank, text: op.text },
    );
  }

  /** `B`, the text the record's handler reads, from the head's text `head`. */
  base(base: number, head: string): string {
    const logs = this.#logs;
    if (logs === undefined) return head;
    const content = Array.from(head, (ch): Element => ({ ch, id: unknown }));
    const rendered = Walker.render(
      logs,
      logs.frontier,
      content,
      { root: this.#length },
      logs.version(base),
    );
    if (rendered === undefined)
      throw new EmbeddedInvariantError(
        `proto: a base did not render (base ${base}, floor ${logs.floor}, length ${this.#length}, head ${Array.from(head).length}, seq ${this.seq}, version ${JSON.stringify(logs.version(base))}, frontier ${JSON.stringify(logs.frontier)}, next ${logs.next})`,
      );
    return rendered.map((element) => element.ch).join("");
  }

  /** Commit `record`, whose handler wrote `written` against `base`, the `B` it read. */
  async commit(record: Record, base: string, written: string): Promise<Committed | undefined> {
    const compiled = Diff.changes(base, written);
    if (compiled.length === 0) return undefined;
    const bytes = Record.changes(compiled);
    const merged = equal(bytes, Record.changes(record.changes));
    const seq = this.seq + 1;
    const author = merged ? this.writer : Writer.deployment().bytes;
    const counter = merged ? record.counter : seq;
    const writer = new Writer(author);
    const removed = Diff.removed(base, compiled);
    const first = new Scalar(writer, merged ? record.clock : this.clock);
    const authored = edits(compiled, removed, minting(first, compiled));
    let outs: Out<Element>[];
    const logs = this.#logs;
    if (logs === undefined) outs = authored.map((edit) => Push.#out(edit));
    else {
      outs = [];
      const last = logs.add(logs.version(record.base), authored);
      if (last !== undefined)
        Walker.merge(logs, logs.frontier, { root: this.#length }, [last], outs);
    }
    const ops: Op[] = [];
    let erased = "";
    let delta = new Delta();
    for (const out of outs) {
      const [op, text] = await this.#op(out);
      ops.push(op);
      erased += text;
      delta = delta.compose(Delta.of(Push.changes([op])[0] as Change));
    }
    const entry = new Entry(seq, writer, counter, this.tree.root, ops);
    const exact = equal(Record.changes(Push.changes(ops)), bytes);
    return {
      merged,
      minted: merged ? 0 : Record.minted(compiled),
      entry,
      delta,
      logged: {
        seq,
        base: record.base,
        writer: author,
        counter,
        changes: merged && !exact ? bytes : undefined,
        removed: merged && removed !== erased ? removed : undefined,
        entry: entry.encode(),
        erased,
        length: this.tree.count,
      },
    };
  }

  static #out(edit: Edit<Element>): Out<Element> {
    return edit.kind === "insert"
      ? { kind: "insert", pos: edit.pos, content: edit.content }
      : { kind: "delete", pos: edit.pos, len: edit.len };
  }

  /** An output op at the head as a canonical op, its expected ids read before it applies. */
  async #op(out: Out<Element>): Promise<[Op, string]> {
    const tree = this.tree;
    if (out.kind === "delete") {
      const first = await tree.id(out.pos);
      if (first === undefined || out.pos + out.len > tree.count)
        throw new EmbeddedInvariantError("proto: a delete past the end");
      const text = await tree.text(out.pos, out.len);
      await tree.replace(out.pos, out.pos + out.len, []);
      return [{ kind: "delete", rank: out.pos, len: out.len, first }, text];
    }
    const left = out.pos === 0 ? undefined : await tree.id(out.pos - 1);
    const first = (out.content[0] as Element).id;
    const text = out.content.map((element) => element.ch).join("");
    await tree.replace(out.pos, out.pos, [new Run(first, text)]);
    return [{ kind: "insert", rank: out.pos, left, first, text }, ""];
  }
}

function equal(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}
