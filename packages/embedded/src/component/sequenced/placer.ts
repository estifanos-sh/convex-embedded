import { EmbeddedInvariantError } from "../../lib/error";
import { Pager } from "../../sequence/digest";
import { Writer } from "../../sequence/id";
import { direct, Lanes, type Own } from "../../sequence/lanes";
import { type Canon, decodeEdits, type Entry, encodeEntry, minted } from "../../sequence/op";
import type { State } from "../../sequence/state";
import type { Doc } from "../server";
import { Bytes } from "./bytes";
import type { Head, Row } from "./fields";
import { Owns } from "./owns";
import { Remap } from "./remap";
import { Versions } from "./versions";
import { View } from "./view";

/**
 * Places queued records of a field of a kind other than text at its head one after another, in the
 * state it holds in memory: each merged on its writer's branch (§4.4) when another writer's entry,
 * or a sequencer's repair, stands past its base, and folded straight onto the head otherwise. A
 * Head record's edits were compiled under the placeholder writer, and are renamed here into the
 * deployment writer's clock, kept on the field row (§2.1).
 */
export class Placer {
  seq: number;
  last: Head["last"];
  prior: number;
  clock: number;
  /** The newest seq whose entry holds a fixup. */
  fixed: number;
  /** The oldest seq the field builds canonical state at: its floor, a base it keeps. */
  readonly #kept: number;
  /** Entry bytes this batch logged. */
  weight = 0;
  /** The head's digest as the entries before rehashed it: each entry rehashes what its ops touch. */
  readonly #pager = new Pager();

  constructor(
    doc: Head,
    private readonly versions: Versions,
    readonly head: State,
  ) {
    ({ seq: this.seq, last: this.last, prior: this.prior, clock: this.clock } = doc);
    this.#kept = doc.floor;
    this.fixed = doc.state?.fixed ?? 0;
  }

  /** Place `record` at the head: its canonical entry, appended to the rows read after it. */
  async place(record: Doc<"records">): Promise<Row> {
    const writer = new Writer(Bytes.of(record.writer));
    const seq = this.seq + 1;
    const fixes = record.fixes === undefined ? [] : Owns.parse(Bytes.of(record.fixes));
    const edits = decodeEdits(Bytes.of(record.changes));
    const own: Own = record.merged
      ? { counter: record.counter, base: record.base, clock: record.clock, writer, edits, fixes }
      : {
          counter: seq,
          base: record.base,
          clock: this.clock,
          writer: Writer.deployment(),
          edits: Remap.head(edits, this.clock),
          fixes,
        };
    const last = this.last;
    const foreign = last === undefined ? 0 : last.writer === record.hex ? this.prior : last.seq;
    const ops: Canon[] = [];
    if (Math.max(foreign, this.fixed) > record.base) {
      const floor = await View.floor(this.versions, writer, record.base, this.seq, this.#kept);
      const pinned = floor === undefined ? undefined : await this.versions.state(floor - 1);
      if (floor === undefined || pinned === undefined)
        throw new EmbeddedInvariantError("sequencer: a queued record's branch below the log");
      const lanes = new Lanes(pinned, writer);
      for (const row of await this.versions.rows(floor - 1, this.seq))
        lanes.row(Versions.placed(row));
      lanes.integrate(this.head, own, seq, false, record.merged ? { seq } : undefined, ops, []);
    } else direct(this.head, own, seq, ops);
    const entry: Entry = {
      seq,
      writer: own.writer,
      counter: own.counter,
      headOf: record.merged ? undefined : { writer, counter: record.counter },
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
      writer: Bytes.buffer(own.writer.bytes),
      counter: own.counter,
      entry: Bytes.buffer(encoded),
      erased: "",
      length: 0,
      ...(record.merged ? { own: Bytes.buffer(Owns.encode(own)) } : {}),
    };
    this.versions.append(row);
    const author = own.writer.hex;
    this.prior = last === undefined || last.writer === author ? this.prior : last.seq;
    this.last = { writer: author, seq };
    this.seq = seq;
    if (!record.merged) this.clock += edits.reduce((sum, edit) => sum + minted(edit), 0);
    if (ops.some((canon) => canon.fixup)) this.fixed = seq;
    this.weight += encoded.length;
    return row;
  }
}
