import { EmbeddedInvariantError } from "../../lib/error";
import { Delta } from "../../sequence/proto/delta";
import { Writer } from "../../sequence/proto/id";
import { Record } from "../../sequence/proto/op";
import type { Tree } from "../../sequence/proto/pages";
import { type Branch, type Logged, Push } from "../../sequence/proto/push";
import type { Doc, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Rows } from "./rows";

/**
 * Places queued records at a field's head one after another, each merged on its writer's branch,
 * in a tree it holds in memory: what a batch then writes.
 */
export class Sequencer {
  readonly rows: Rows;
  seq: number;
  last: Head["last"];
  prior: number;
  clock: number;
  delta = new Delta();

  constructor(
    db: QueryCtx["db"],
    private readonly doc: Head,
    readonly tree: Tree,
  ) {
    this.rows = new Rows(db, doc.field, doc.seq);
    ({ seq: this.seq, last: this.last, prior: this.prior, clock: this.clock } = doc);
  }

  /** Place `record` at the head: its canonical entry, appended to the rows read after it. */
  async place(record: Doc<"records">): Promise<Logged> {
    const { doc, rows } = this;
    const writer = Bytes.of(record.writer);
    const last = this.last;
    const foreign = last === undefined ? 0 : last.writer === record.hex ? this.prior : last.seq;
    let branch: Branch | undefined;
    if (foreign > record.base) {
      const past = await rows.since(record.base);
      const floor = Push.floor(writer, record.base, past);
      if (floor - 1 < doc.floor)
        throw new EmbeddedInvariantError("sequencer: a queued record's branch below the log");
      const before = await rows.at(floor - 1);
      const length = before?.length ?? (floor - 1 === 0 ? doc.initial : undefined);
      if (length === undefined) throw new EmbeddedInvariantError("sequencer: a branch's length");
      branch = { length, logged: await rows.since(floor - 1), floor };
    }
    const committed = await new Push(this.tree, this.seq, writer, branch, this.clock).sequence(
      record.counter,
      record.base,
      record.clock,
      {
        merged: record.merged,
        changes: Record.parse(Bytes.of(record.changes)),
        removed: record.removed,
      },
    );
    const { logged } = committed;
    rows.append(logged);
    const author = new Writer(logged.writer).hex;
    this.prior = last === undefined || last.writer === author ? this.prior : last.seq;
    this.last = { writer: author, seq: logged.seq };
    this.seq = logged.seq;
    this.clock += committed.minted;
    this.delta = this.delta.compose(committed.delta);
    return logged;
  }
}
