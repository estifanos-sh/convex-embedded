import { EmbeddedInvariantError } from "../../lib/error";
import { Delta } from "../../sequence/text/delta";
import { Record } from "../../sequence/text/push";
import type { Tree } from "../../sequence/text/pages";
import { type Branch, type Logged, Push } from "../../sequence/text/push";
import type { Doc, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Rows } from "./rows";

/**
 * Places queued records at a field's head one after another, each on its writer's branch, in a
 * tree it holds in memory: what a batch then writes. A Head entry counts as its record's writer's,
 * as that writer's later records fold it; an empty one (a field its record wrote that its run left
 * as it was) places no op and reads no branch.
 */
export class Sequencer {
  readonly rows: Rows;
  seq: number;
  last: Head["last"];
  prior: number;
  delta = new Delta();

  constructor(
    db: QueryCtx["db"],
    private readonly doc: Head,
    readonly tree: Tree,
  ) {
    this.rows = new Rows(db, doc.field, doc.seq);
    ({ seq: this.seq, last: this.last, prior: this.prior } = doc);
  }

  /** Place `record` at the head: its canonical entry, appended to the rows read after it. */
  async place(record: Doc<"records">): Promise<Logged> {
    const { doc, rows } = this;
    const writer = Bytes.of(record.writer);
    const last = this.last;
    const foreign = last === undefined ? 0 : last.writer === record.hex ? this.prior : last.seq;
    const changes = Record.parse(Bytes.of(record.changes));
    let branch: Branch | undefined;
    if (changes.length > 0 && foreign > record.base) {
      const past = await rows.since(record.base);
      const floor = Push.floor(writer, record.base, past, doc.floor);
      if (floor - 1 < doc.floor)
        throw new EmbeddedInvariantError("sequencer: a queued record's branch below the log");
      const before = await rows.at(floor - 1);
      const length = before?.length ?? (floor - 1 === 0 ? doc.initial : undefined);
      if (length === undefined) throw new EmbeddedInvariantError("sequencer: a branch's length");
      branch = { length, logged: await rows.since(floor - 1), floor };
    }
    const committed = await new Push(this.tree, this.seq, writer, branch).sequence(
      record.counter,
      record.base,
      record.clock,
      { merged: record.merged, changes, removed: record.removed },
    );
    const { logged } = committed;
    rows.append(logged);
    this.prior = last === undefined || last.writer === record.hex ? this.prior : last.seq;
    this.last = { writer: record.hex, seq: logged.seq };
    this.seq = logged.seq;
    this.delta = this.delta.compose(committed.delta);
    return logged;
  }
}
