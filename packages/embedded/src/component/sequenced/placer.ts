import { EmbeddedInvariantError } from "../../lib/error";
import { Pager } from "../../sequence/digest";
import { Writer } from "../../sequence/id";
import { direct, Lanes, type Own } from "../../sequence/lanes";
import { type Canon, decodeEdits, type Entry, encodeEntry } from "../../sequence/op";
import type { State } from "../../sequence/state";
import type { Doc } from "../server";
import { Bytes } from "./bytes";
import type { Head, Row } from "./fields";
import { Owns } from "./owns";
import { Versions } from "./versions";
import { View } from "./view";

/**
 * Places queued records of a field of a kind other than text at its head one after another, in the
 * state it holds in memory: each on its writer's branch (§4.4) when another writer's entry, or a
 * sequencer's repair, stands past its base, and folded straight onto the head otherwise. A Head
 * record's edits stand as its push compiled them, under its Head writer (§2.1); its entry is the
 * deployment's, names the record (`headOf`), and is its writer's own on that writer's branch, as
 * the writer's later records fold it in their `B`.
 */
export class Placer {
  seq: number;
  last: Head["last"];
  prior: number;
  /** The newest seq whose entry holds a fixup. */
  fixed: number;
  /** The oldest seq the field builds canonical state at: its floor, a base it keeps. */
  readonly #kept: number;
  /** Entry bytes this batch logged. */
  weight = 0;
  /** The head's digest as the entries before rehashed it: each entry rehashes what its ops touch. */
  readonly #pager = new Pager();
  /**
   * The branch the last placement on a writer's branch built, and the seq it holds the log
   * through: a later record of the same writer on the same floor goes on with it, reading only
   * the rows placed since, so a batch replays the log past a branch's floor once, not once a record.
   */
  #branch: { writer: string; floor: number; lanes: Lanes; through: number } | undefined;

  constructor(
    doc: Head,
    private readonly versions: Versions,
    readonly head: State,
  ) {
    ({ seq: this.seq, last: this.last, prior: this.prior } = doc);
    this.#kept = doc.floor;
    this.fixed = doc.state?.fixed ?? 0;
  }

  /** Place `record` at the head: its canonical entry, appended to the rows read after it. */
  async place(record: Doc<"records">): Promise<Row> {
    const writer = new Writer(Bytes.of(record.writer));
    const seq = this.seq + 1;
    const own: Own = {
      counter: record.counter,
      base: record.base,
      clock: record.merged ? record.clock : 0,
      writer: record.merged ? writer : Writer.head(writer, record.counter),
      edits: decodeEdits(Bytes.of(record.changes)),
      fixes: record.fixes === undefined ? [] : Owns.parse(Bytes.of(record.fixes)),
    };
    const last = this.last;
    const foreign = last === undefined ? 0 : last.writer === record.hex ? this.prior : last.seq;
    const ops: Canon[] = [];
    if (own.edits.length > 0 && Math.max(foreign, this.fixed) > record.base) {
      const floor = await View.floor(this.versions, writer, record.base, this.seq, this.#kept);
      if (floor === undefined)
        throw new EmbeddedInvariantError("sequencer: a queued record's branch below the log");
      let branch = this.#branch;
      if (branch === undefined || branch.writer !== record.hex || branch.floor !== floor) {
        const pinned = await this.versions.state(floor - 1);
        if (pinned === undefined)
          throw new EmbeddedInvariantError("sequencer: a queued record's branch below the log");
        branch = {
          writer: record.hex,
          floor,
          lanes: new Lanes(pinned, writer),
          through: floor - 1,
        };
      }
      for (const row of await this.versions.rows(branch.through, this.seq))
        branch.lanes.row(Versions.placed(row));
      branch.lanes.integrate(this.head, own, seq, false, { seq }, ops, []);
      this.#branch = { ...branch, through: seq };
    } else direct(this.head, own, seq, ops);
    const head = record.merged ? undefined : { writer, counter: record.counter };
    const entry: Entry = {
      seq,
      writer: record.merged ? writer : Writer.deployment(),
      counter: record.merged ? record.counter : seq,
      headOf: head,
      root: this.#pager.root(
        this.head,
        ops.map((canon) => canon.path),
      ),
      ops,
    };
    const encoded = encodeEntry(entry);
    const row: Row = {
      seq,
      base: record.base,
      writer: Bytes.buffer(entry.writer.bytes),
      counter: entry.counter,
      ...(head === undefined ? {} : { head: { writer: record.writer, counter: head.counter } }),
      entry: Bytes.buffer(encoded),
      erased: "",
      length: 0,
      own: Bytes.buffer(Owns.encode(own)),
    };
    this.versions.append(row);
    this.prior = last === undefined || last.writer === record.hex ? this.prior : last.seq;
    this.last = { writer: record.hex, seq };
    this.seq = seq;
    if (ops.some((canon) => canon.fixup)) this.fixed = seq;
    this.weight += encoded.length;
    return row;
  }
}
