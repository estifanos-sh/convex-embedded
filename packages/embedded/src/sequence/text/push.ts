/**
 * The deployment's half of a text record under model A (protocol §2.2, §4.2, §4.4), in the
 * sequenced push: the push compiles the handler's write `W` against the `B` it read (canonical(S)
 * from the immutable copy, with the writer's own merged records past S merged on top by the
 * walker), merging the record's changes when the compile reproduces them byte for byte and
 * authoring the run's compile otherwise (Head), named by the deployment's writer, its scalars minted
 * under the record's Head writer. The sequencer then places it: merged with every other writer's
 * entry since its base on its writer's branch (§4.4), where every other writer's entry is its
 * canonical ops in seq order and only this writer's own entries (its merged records, and the Heads
 * written for its records) keep the bases they were authored against, and emitted as the next
 * canonical entry, its
 * ops at the head with the ids they expect and mint, read from and applied to the visible tree
 * (`pages.ts`) at the cost of the pages they touch.
 */
import { EmbeddedInvariantError, EmbeddedInvalidArgumentError } from "../../lib/error";
import { Diff } from "../diff";
import { type Entries, type Entry as GraphEntry, History } from "../history";
import { Id as Scalar, Writer } from "../id";
import type { Edit, Run as LogRun } from "../log";
import {
  type Canon,
  type Change as Edited,
  decodeEdits,
  decodeEntry,
  decodeRecord,
  editBytes,
  type Entry,
  encodeEntry,
  positionalEdits,
} from "../op";
import type { Source } from "../source";
import { type Out, Walker } from "../walker";
import { Delta, scalars, type Text as Change } from "./delta";
import type { Tree } from "./pages";
import { Pieces } from "./pieces";
import { Run } from "./visible";

/**
 * A text field's record as its push reads it: the record's counter and first clock, and its one
 * field's base and changes at the field's root. Its bytes are the one record codec's (`op.ts`).
 */
export class Record {
  constructor(
    readonly counter: number,
    readonly base: number,
    /** The first clock the record's inserts mint, in order. */
    readonly clock: number,
    readonly changes: readonly Change[],
  ) {}

  /** The changes' bytes: the edits they are at the field's root, as model A compares them. */
  static changes(changes: readonly Change[]): Uint8Array {
    return editBytes(changes.map((change) => ({ path: [], change })));
  }

  /** The changes `Record.changes` wrote. */
  static parse(bytes: Uint8Array): Change[] {
    return Record.#text(decodeEdits(bytes).map((edit) => edit.change));
  }

  static decode(bytes: Uint8Array): Record {
    const record = decodeRecord(bytes);
    const [write, ...rest] = record.fields;
    if (write === undefined || rest.length > 0)
      throw new EmbeddedInvalidArgumentError("a text record writes one field");
    return new Record(
      record.counter,
      write.base,
      record.clock,
      Record.#text(positionalEdits(write.edits).map((edit) => edit.change)),
    );
  }

  static #text(changes: readonly Edited[]): Change[] {
    const out: Change[] = [];
    for (const change of changes)
      if (change.kind === "insert" || change.kind === "delete") out.push(change);
      else throw new EmbeddedInvalidArgumentError("a text record holds insertions and deletions");
    return out;
  }
}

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
  /** A Head entry's: the record it was written for, which its writer's branch holds as its own. */
  readonly head?: { readonly writer: Uint8Array; readonly counter: number } | undefined;
  /**
   * The changes as authored (a Head's as the deployment wrote them), against canonical(base) and
   * the writer's own entries past it, kept only where they are not the entry's ops: a record
   * placed at the head authored exactly those.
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

/** A record's write as the push compiled it against `B`: what its sequencing applies. */
export interface Compiled {
  readonly merged: boolean;
  /** The record's changes when merged, else the run's own (`compile(B, W)`). */
  readonly changes: readonly Change[];
  /** The text `changes`' deletes take from `B`. */
  readonly removed: string;
}

/**
 * A record of the pushing writer the canonical state at its record's base lacks, as it settled:
 * merged, its scalars minted under its writer from `clock`, or a Head, under the record's Head
 * writer (`Writer.head`, by its `counter`).
 */
export interface Pending extends Compiled {
  readonly counter: number;
  readonly base: number;
  readonly clock: number;
}

/** What a commit writes: its outcome, the log row, and its change to the head's text. */
export interface Committed {
  readonly merged: boolean;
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

  /**
   * A merged record of this writer that no loaded entry holds yet, authored at `base`: past every
   * canonical seq, so every version from here on carries it.
   */
  pending(base: number, edits: readonly Edit<Element>[]): number | undefined {
    const last = this.add(this.version(base), edits);
    if (last !== undefined) this.#own.push([Number.POSITIVE_INFINITY, last]);
    return last;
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
    const head = logged.head;
    if (Push.mine(logged, this.writer)) {
      const ops = decodeEntry(logged.entry).ops;
      const changes =
        logged.changes === undefined ? Push.changes(ops) : Record.parse(logged.changes);
      // A placed record's every inserted scalar is in its canonical ops, however the merge split
      // them, so the least of their clocks is the record's own.
      const clock = Math.min(
        ...ops.flatMap(({ op }) => (op.kind === "insert" ? [op.first.clock] : [])),
      );
      const author =
        head === undefined
          ? new Writer(logged.writer)
          : Writer.head(new Writer(head.writer), head.counter);
      last = this.add(
        this.version(logged.base),
        edits(
          changes,
          logged.removed ?? logged.erased,
          minting(new Scalar(author, clock), changes),
        ),
      );
      if (last !== undefined) this.#own.push([logged.seq, last]);
    } else {
      const entry = decodeEntry(logged.entry);
      const firsts = entry.ops.flatMap(({ op }) => (op.kind === "insert" ? [op.first] : []));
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
  ) {
    this.#logs =
      branch === undefined
        ? undefined
        : new Logs(new Writer(writer).hex, branch.floor, branch.logged);
    this.#length = branch?.length ?? 0;
  }

  /**
   * A writer's own logged entry as the record it settled as, for a `B` past whose base it
   * stands: merged as authored, or the Head the deployment wrote, as `Logs` replays it.
   */
  static settled(this: void, logged: Logged): Pending {
    const ops = decodeEntry(logged.entry).ops;
    const clocks = ops.flatMap(({ op }) => (op.kind === "insert" ? [op.first.clock] : []));
    return {
      merged: logged.head === undefined,
      counter: logged.head?.counter ?? logged.counter,
      base: logged.base,
      clock: clocks.length === 0 ? 0 : Math.min(...clocks),
      changes: logged.changes === undefined ? Push.changes(ops) : Record.parse(logged.changes),
      removed: logged.removed ?? logged.erased,
    };
  }

  /** Whether a logged entry is `writer`'s (in hex) record: merged, or the Head written for it. */
  static mine(this: void, logged: Logged, writer: string): boolean {
    return (
      new Writer(logged.writer).hex === writer ||
      (logged.head !== undefined && new Writer(logged.head.writer).hex === writer)
    );
  }

  /**
   * The seq a push of a record on `base` loads from, given the entries past `base`, but never
   * below `kept`, the oldest seq the field still builds: an entry standing below it stands, on the
   * branch, on the state there.
   */
  static floor(writer: Uint8Array, base: number, past: readonly Logged[], kept = 0): number {
    const hex = new Writer(writer).hex;
    let floor = base;
    for (const entry of past)
      if (Push.mine(entry, hex)) floor = Math.max(kept, Math.min(floor, entry.base));
    return floor + 1;
  }

  /** A text entry's ops as the changes they make at the field's root. */
  static changes(ops: readonly Canon[]): Change[] {
    return ops.flatMap(({ op }): Change[] =>
      op.kind === "delete"
        ? [{ kind: "delete", rank: op.rank, len: op.len }]
        : op.kind === "insert"
          ? [{ kind: "insert", rank: op.rank, text: op.text }]
          : [],
    );
  }

  /**
   * The handler's write `written` against `base`, the `B` it read, compiled: merged when it
   * reproduces the record's changes byte for byte, a Head of the run's own changes otherwise, and
   * nothing when it writes `B` unchanged.
   */
  static compile(record: Record, base: string, written: string): Compiled | undefined {
    const changes = Diff.textChanges(base, written);
    if (changes.length === 0) return undefined;
    return {
      merged: equal(Record.changes(changes), Record.changes(record.changes)),
      changes,
      removed: Diff.removed(base, changes),
    };
  }

  /**
   * Sequence a compiled record at the head: its changes, or for a Head the run's, merged with every
   * other writer's entry since its base on this writer's branch, emitted as the next canonical
   * entry with the ids its ops expect and mint.
   */
  async sequence(
    counter: number,
    base: number,
    clock: number,
    compiled: Compiled,
  ): Promise<Committed> {
    const { merged, changes, removed } = compiled;
    const bytes = Record.changes(changes);
    const seq = this.seq + 1;
    const author = merged ? this.writer : Writer.deployment().bytes;
    const writer = new Writer(author);
    const first = merged
      ? new Scalar(writer, clock)
      : new Scalar(Writer.head(new Writer(this.writer), counter), 0);
    const authored = edits(changes, removed, minting(first, changes));
    let outs: Out<Element>[];
    const logs = this.#logs;
    if (logs === undefined) outs = authored.map((edit) => Push.#out(edit));
    else {
      outs = [];
      const last = logs.add(logs.version(base), authored);
      if (last !== undefined)
        Walker.merge(logs, logs.frontier, { root: this.#length }, [last], outs);
    }
    const ops: Canon[] = [];
    let erased = "";
    let delta = new Delta();
    for (const out of outs) {
      const [op, text] = await this.#op(out);
      ops.push({ path: [], op, fixup: false });
      erased += text;
      for (const change of Push.changes([{ path: [], op, fixup: false }]))
        delta = delta.compose(Delta.of(change));
    }
    const entry: Entry = {
      seq,
      writer,
      counter: merged ? counter : seq,
      headOf: merged ? undefined : { writer: new Writer(this.writer), counter },
      root: this.tree.root,
      ops,
      resolved: [],
    };
    const exact = equal(Record.changes(Push.changes(ops)), bytes);
    return {
      merged,
      entry,
      delta,
      logged: {
        seq,
        base,
        writer: author,
        counter: merged ? counter : seq,
        head: merged ? undefined : { writer: this.writer, counter },
        changes: exact ? undefined : bytes,
        removed: removed === erased ? undefined : removed,
        entry: encodeEntry(entry),
        erased,
        length: this.tree.count,
      },
    };
  }

  /**
   * `B` for a record on `base` whose writer has merged records the canonical state at `base`
   * does not hold yet (`pending`, in counter order, queued or sequenced past it): canonical(base)
   * is `text`, and `branch` holds the log through `base` from the oldest base in play.
   */
  static ahead(
    writer: Uint8Array,
    base: number,
    text: string,
    branch: Branch,
    pending: readonly Pending[],
  ): { readonly text: string; readonly pieces: Pieces } {
    const logs = new Logs(new Writer(writer).hex, branch.floor, branch.logged);
    let last: number | undefined;
    for (const record of pending)
      last =
        logs.pending(
          record.base,
          edits(
            record.changes,
            record.removed,
            minting(Push.first(writer, record), record.changes),
          ),
        ) ?? last;
    const chars = Array.from(text);
    const pieces = new Pieces(chars.length);
    if (last === undefined) return { text, pieces };
    // The pending records are the only events past the canonical frontier, so the merge replays
    // the canonical ones over the placeholder and emits these as ops on canonical(base)'s text.
    const outs: Out<Element>[] = [];
    Walker.merge(logs, logs.frontier, { root: branch.length }, [last], outs);
    for (const out of outs)
      if (out.kind === "insert") {
        chars.splice(out.pos, 0, ...out.content.map((element) => element.ch));
        let at = 0;
        while (at < out.content.length) {
          const first = out.content[at] as Element;
          let end = at + 1;
          let run = first.ch;
          while (end < out.content.length) {
            const next = out.content[end] as Element;
            if (!first.id.add(end - at - 1).precedes(next.id)) break;
            run += next.ch;
            end++;
          }
          pieces.insert(out.pos + at, first.id, run);
          at = end;
        }
      } else {
        chars.splice(out.pos, out.len);
        pieces.delete(out.pos, out.len);
      }
    return { text: chars.join(""), pieces };
  }

  /** The first scalar a record of `writer` mints, as it settled: its own, or its Head's. */
  static first(this: void, writer: Uint8Array, record: Pending): Scalar {
    const author = new Writer(writer);
    return record.merged
      ? new Scalar(author, record.clock)
      : new Scalar(Writer.head(author, record.counter), record.clock);
  }

  /** Place a record of `writer`, authored on the view `pieces` holds, on it. */
  static place(this: void, pieces: Pieces, writer: Uint8Array, record: Pending): void {
    let next = Push.first(writer, record);
    for (const change of record.changes)
      if (change.kind === "insert") {
        pieces.insert(change.rank, next, change.text);
        next = next.add(scalars(change.text));
      } else pieces.delete(change.rank, change.len);
  }

  static #out(edit: Edit<Element>): Out<Element> {
    return edit.kind === "insert"
      ? { kind: "insert", pos: edit.pos, content: edit.content }
      : { kind: "delete", pos: edit.pos, len: edit.len };
  }

  /** An output op at the head as a canonical op, its expected ids read before it applies. */
  async #op(out: Out<Element>): Promise<[Canon["op"], string]> {
    const tree = this.tree;
    if (out.kind === "delete") {
      const first = await tree.id(out.pos);
      if (first === undefined || out.pos + out.len > tree.count)
        throw new EmbeddedInvariantError("sequence: a delete past the end");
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
