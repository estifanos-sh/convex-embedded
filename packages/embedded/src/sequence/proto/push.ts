/**
 * The deployment's push of one text record under model A (protocol §2.2, §4.2, §4.4): render the
 * record's base `B` (canonical(S) and the replica's own entries past S) with the walker, compile
 * the handler's write `W` against it, merge the record's changes when the compile reproduces them
 * byte for byte and the run's compile under the deployment's writer otherwise (Head), and emit
 * the canonical entry: its ops at the head, each with the ids it expects and mints.
 *
 * The walker reads the canonical history as one writer's branch sees it (§4.4): every other
 * writer's entry is its canonical ops, applied in seq order on the prefix before it, and only this
 * writer's own entries keep the bases they were authored against. So a push replays the entries
 * past its writer's oldest base still in play, and never the history behind it, however long the
 * writers have been typing concurrently.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { type Entries, type Entry as GraphEntry, History } from "../history";
import type { Edit, Run as LogRun } from "../log";
import type { Source } from "../source";
import { type Out, Walker } from "../walker";
import { Diff } from "./diff";
import { Scalar, Writer } from "./id";
import { type Change, Entry, type Op, Record } from "./op";
import { Run, Runs } from "./visible";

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
  /** The changes as authored, against canonical(base) and the writer's own entries past it. */
  readonly changes: Uint8Array;
  /** The text the authored changes' deletes removed, in order. */
  readonly removed: string;
  /** The canonical entry: its ops at the prefix before it, with ids. */
  readonly entry: Uint8Array;
  /** The text the canonical ops' deletes removed, in order. */
  readonly erased: string;
  /** The visible length after this entry. */
  readonly length: number;
}

export interface Head {
  readonly seq: number;
  readonly runs: Runs;
}

/** What a commit writes: its outcome, the log row and the head after it. */
export interface Committed {
  readonly merged: boolean;
  readonly entry: Entry;
  readonly logged: Logged;
  readonly head: Head;
}

const unknown = new Scalar(new Writer(new Uint8Array(17)), 0, 0, 0);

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
      const writer = new Writer(logged.writer);
      last = this.add(
        this.version(logged.base),
        edits(
          Record.parse(logged.changes),
          logged.removed,
          (ordinal) => new Scalar(writer, logged.counter, ordinal, 0),
        ),
      );
      if (last !== undefined) this.#own.push([logged.seq, last]);
    } else {
      const entry = Entry.decode(logged.entry);
      const firsts = entry.ops.flatMap((op) => (op.kind === "insert" ? [op.first] : []));
      const changes: Change[] = entry.ops.map((op) =>
        op.kind === "delete"
          ? { kind: "delete", rank: op.rank, len: op.len }
          : { kind: "insert", rank: op.rank, text: op.text },
      );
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
  readonly #logs: Logs;

  constructor(
    readonly head: Head,
    readonly writer: Uint8Array,
    /** canonical(floor − 1)'s visible length: the placeholder every loaded entry stands on. */
    readonly length: number,
    /** The log from `floor` through the head. */
    readonly logged: readonly Logged[],
    floor: number,
  ) {
    this.#logs = new Logs(new Writer(writer).hex, floor, logged);
  }

  /** The seq a push of a record on `base` loads from, given the entries past `base`. */
  static floor(writer: Uint8Array, base: number, past: readonly Logged[]): number {
    const hex = new Writer(writer).hex;
    let floor = base;
    for (const entry of past)
      if (new Writer(entry.writer).hex === hex) floor = Math.min(floor, entry.base);
    return floor + 1;
  }

  #current(base: number): boolean {
    const hex = new Writer(this.writer).hex;
    return this.logged.every((entry) => entry.seq <= base || new Writer(entry.writer).hex === hex);
  }

  #content(): Element[] {
    const content: Element[] = [];
    for (const run of this.head.runs.runs) {
      let at = 0;
      for (const ch of run.text) content.push({ ch, id: run.first.add(at++) });
    }
    return content;
  }

  /** `B`: the text the record's handler reads. */
  base(base: number): string {
    if (this.#current(base)) return this.head.runs.text;
    const rendered = Walker.render(
      this.#logs,
      this.#logs.frontier,
      this.#content(),
      { root: this.length },
      this.#logs.version(base),
    );
    if (rendered === undefined) throw new EmbeddedInvariantError("proto: a base did not render");
    return rendered.map((element) => element.ch).join("");
  }

  /** Commit `record`, whose handler wrote `written` against `B`: Merge or Head. */
  commit(record: Record, written: string): Committed | undefined {
    const base = this.base(record.base);
    const compiled = Diff.changes(base, written);
    if (compiled.length === 0) return undefined;
    const bytes = Record.changes(compiled);
    const merged = equal(bytes, Record.changes(record.changes));
    const seq = this.head.seq + 1;
    const author = merged ? this.writer : Writer.deployment().bytes;
    const counter = merged ? record.counter : seq;
    const writer = new Writer(author);
    const removed = Push.#removed(base, compiled);
    const authored = edits(compiled, removed, (ordinal) => new Scalar(writer, counter, ordinal, 0));
    const runs = new Runs(this.head.runs.runs.map((run) => new Run(run.first, run.text)));
    const ops: Op[] = [];
    let erased = "";
    let outs: Out<Element>[];
    if (this.#current(record.base)) outs = authored.map((edit) => Push.#out(edit));
    else {
      outs = [];
      const last = this.#logs.add(this.#logs.version(record.base), authored);
      if (last !== undefined)
        Walker.merge(this.#logs, this.#logs.frontier, { root: this.length }, [last], outs);
    }
    for (const out of outs) {
      const [op, text] = Push.#op(runs, out);
      ops.push(op);
      erased += text;
    }
    const entry = new Entry(seq, writer, counter, runs.root, ops);
    return {
      merged,
      entry,
      logged: {
        seq,
        base: record.base,
        writer: author,
        counter,
        changes: bytes,
        removed,
        entry: entry.encode(),
        erased,
        length: runs.len,
      },
      head: { seq, runs },
    };
  }

  /** The text `changes`' deletes take from `base`, in order. */
  static #removed(base: string, changes: readonly Change[]): string {
    const chars = Array.from(base);
    let removed = "";
    for (const change of changes) {
      if (change.kind === "delete") {
        removed += chars.slice(change.rank, change.rank + change.len).join("");
        chars.splice(change.rank, change.len);
      } else chars.splice(change.rank, 0, ...Array.from(change.text));
    }
    return removed;
  }

  static #out(edit: Edit<Element>): Out<Element> {
    return edit.kind === "insert"
      ? { kind: "insert", pos: edit.pos, content: edit.content }
      : { kind: "delete", pos: edit.pos, len: edit.len };
  }

  /** An output op at the head as a canonical op, its expected ids read before it applies. */
  static #op(runs: Runs, out: Out<Element>): [Op, string] {
    if (out.kind === "delete") {
      const text = Array.from(runs.text)
        .slice(out.pos, out.pos + out.len)
        .join("");
      const first = runs.delete(out.pos, out.len);
      if (first === undefined) throw new EmbeddedInvariantError("proto: a delete past the end");
      return [{ kind: "delete", rank: out.pos, len: out.len, first }, text];
    }
    const left = out.pos === 0 ? undefined : runs.id(out.pos - 1);
    const first = (out.content[0] as Element).id;
    const text = out.content.map((element) => element.ch).join("");
    runs.insert(out.pos, first, text);
    return [{ kind: "insert", rank: out.pos, left, first, text }, ""];
  }
}

function equal(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}
