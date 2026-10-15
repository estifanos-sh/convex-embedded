import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Writer } from "../../sequence/id";
import type { Row as Placed } from "../../sequence/lanes";
import { decodeEntry, type HeadOf } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { State } from "../../sequence/state";
import type { Meter } from "../meter";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Row } from "./fields";
import { Log } from "./log";
import { Owns } from "./owns";
import { States } from "./states";

/** Bytes of a base one `states` document holds. */
const PART = LIMITS.documentBytes / 2;

/**
 * The canonical states of a field of a kind other than text, read as a push or a batch reads them
 * without conflicting with the sequencer that writes past them: canonical(S) is the newest base at
 * or below S (`states`, the whole state after a batch, immutable) with the log rows past it
 * through S applied. A base is written once the entries logged since the newest weigh as much as
 * it, so a read applies at most a base's weight of log.
 */
export class Versions {
  /** The log rows read so far, by seq. */
  readonly #rows = new Map<number, Row>();
  /**
   * The bases found so far, each with the seqs a read found it the newest at or below, its state
   * decoded once and copied for each read that builds on it.
   */
  readonly #bases: { readonly seq: number; through: number; readonly state: State }[] = [];
  /** The newest canonical state built, which a read at or past its seq on its base carries on. */
  #built: { readonly base: number; readonly seq: number; readonly state: State } | undefined;

  constructor(
    protected readonly db: QueryCtx["db"],
    protected readonly field: string,
    readonly kind: Kind,
  ) {}

  /**
   * A log row as a writer's branch reads it: its ops, and its record's own edits, a merged
   * record's under its writer and a Head's under the record's Head writer.
   */
  static placed(this: void, row: Row): Placed {
    const writer = new Writer(Bytes.of(row.writer));
    const headOf = Versions.of(row);
    return {
      seq: row.seq,
      writer,
      counter: row.counter,
      headOf,
      ops: decodeEntry(Bytes.of(row.entry)).ops,
      own:
        row.own === undefined
          ? undefined
          : headOf === undefined
            ? Owns.decode(writer, row.counter, Bytes.of(row.own))
            : Owns.decode(
                Writer.head(headOf.writer, headOf.counter),
                headOf.counter,
                Bytes.of(row.own),
              ),
    };
  }

  /** The record a Head row was written for. */
  static of(this: void, row: Row): HeadOf | undefined {
    return row.head === undefined
      ? undefined
      : { writer: new Writer(Bytes.of(row.head.writer)), counter: row.head.counter };
  }

  /** Whether a log row is `writer`'s record on its branch: merged as authored, or its Head. */
  static mine(this: void, row: Row, writer: Writer): boolean {
    return (
      row.own !== undefined &&
      (new Writer(Bytes.of(row.writer)).equals(writer) ||
        (Versions.of(row)?.writer.equals(writer) ?? false))
    );
  }

  /** The log rows `(after, through]`. */
  async rows(after: number, through: number): Promise<Row[]> {
    const rows = await this.held(after, through);
    if (rows === undefined)
      throw new EmbeddedInvariantError("sequencer: a log row below the floor");
    return rows;
  }

  /** The log rows `(after, through]`, or nothing when the log no longer holds them all. */
  async held(after: number, through: number): Promise<Row[] | undefined> {
    let first: number | undefined;
    let last = after;
    for (let seq = after + 1; seq <= through; seq++)
      if (!this.#rows.has(seq)) {
        first ??= seq;
        last = seq;
      }
    if (first !== undefined)
      for (const row of await new Log(this.db, this.field).rows(first - 1, last))
        this.#rows.set(row.seq, row);
    const out: Row[] = [];
    for (let seq = after + 1; seq <= through; seq++) {
      const row = this.#rows.get(seq);
      if (row === undefined) return undefined;
      out.push(row);
    }
    return out;
  }

  /** The log rows at `seqs` (ascending) the log still holds, each read once. */
  async at(seqs: readonly number[]): Promise<Row[]> {
    const missing = seqs.filter((seq) => !this.#rows.has(seq));
    for (const row of await new Log(this.db, this.field).at(missing)) this.#rows.set(row.seq, row);
    return seqs.flatMap((seq) => this.#rows.get(seq) ?? []);
  }

  /** The seq of the oldest base the field keeps, below which no canonical state is built. */
  async kept(): Promise<number | undefined> {
    const oldest = await this.db
      .query("states")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field))
      .first();
    return oldest?.seq;
  }

  /** Keep a row a batch appends, so a later read of it this transaction finds it. */
  append(row: Row): void {
    this.#rows.set(row.seq, row);
  }

  /** The seq of the newest base at or below `seq`, if one is kept. */
  async newest(seq: number): Promise<number | undefined> {
    const newest = await this.db
      .query("states")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")
      .first();
    return newest?.seq;
  }

  /**
   * The newest base at or below `seq`, its parts read in the one range that finds it, once: a
   * base found the newest at or below a later seq is the newest at or below every seq between.
   */
  async #base(seq: number): Promise<{ seq: number; state: State } | undefined> {
    const found = this.#bases.find((base) => base.seq <= seq && seq <= base.through);
    if (found !== undefined) return found;
    const read = await this.#read(seq);
    if (read === undefined) return undefined;
    const known = this.#bases.find((base) => base.seq === read.seq);
    if (known === undefined) {
      this.#bases.push({ ...read, through: seq });
      return read;
    }
    known.through = Math.max(known.through, seq);
    return known;
  }

  async #read(seq: number): Promise<{ seq: number; state: State } | undefined> {
    const parts: Doc<"states">[] = [];
    for await (const part of this.db
      .query("states")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")) {
      if (parts[0] !== undefined && part.seq !== parts[0].seq) break;
      parts.push(part);
    }
    const [newest] = parts;
    if (newest === undefined) return undefined;
    parts.reverse();
    const bytes = new Uint8Array(parts.reduce((sum, part) => sum + part.data.byteLength, 0));
    let at = 0;
    for (const part of parts) {
      bytes.set(Bytes.of(part.data), at);
      at += part.data.byteLength;
    }
    return { seq: newest.seq, state: States.decode(this.kind, bytes) };
  }

  /** canonical(seq), or nothing once the bases at or below it are collected. */
  async state(seq: number): Promise<State | undefined> {
    const base = await this.#base(seq);
    if (base === undefined) return undefined;
    const built = this.#built;
    const from = built !== undefined && built.base === base.seq && built.seq <= seq ? built : base;
    const state = from.state.clone();
    for (const row of await this.rows(from.seq, seq)) Versions.apply(state, row);
    this.#built = { base: base.seq, seq, state: state.clone() };
    return state;
  }

  /** Apply a log row's ops to `state`, each tagged with the row's seq and its index. */
  static apply(this: void, state: State, row: Row): void {
    decodeEntry(Bytes.of(row.entry)).ops.forEach((canon, index) =>
      state.apply(canon, [row.seq, index]),
    );
  }
}

/** The bases as the sequencer and a field's creation write them. */
export class Bases extends Versions {
  constructor(
    protected override readonly db: MutationCtx["db"],
    field: string,
    kind: Kind,
  ) {
    super(db, field, kind);
  }

  /** Write `state` as the base at `seq`; answers its size. */
  async write(seq: number, state: State): Promise<number> {
    const bytes = States.encode(state);
    for (let at = 0, part = 0; part === 0 || at < bytes.length; part++, at += PART)
      await this.db.insert("states", {
        field: this.field,
        seq,
        part,
        data: Bytes.buffer(bytes.subarray(at, at + PART)),
      });
    return bytes.length;
  }

  /** Delete the base parts below `seq`, as many as `meter` leaves room for. */
  async sweep(seq: number, meter: Meter): Promise<number> {
    const dead = await this.db
      .query("states")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lt("seq", seq))
      .take(await meter.room(Number.POSITIVE_INFINITY));
    for (const part of dead) await this.db.delete(part._id);
    return dead.length;
  }
}
