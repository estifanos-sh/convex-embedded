import { ConvexError, type Value } from "convex/values";

import { EmbeddedError } from "../../lib/error";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Fold } from "../../sequence/fold/field";
import { type Frontier, type Op, Row } from "../../sequence/fold/row";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Logged } from "./log";
import { Routes } from "./route";
import type { Whole } from "../../../../../docs/spec/fields/log.yaml";
import type { Unheld } from "../../../../../docs/spec/fields/merge.yaml";

const below = (op: Op, depth: number): Op => ({ ...op, path: op.path.slice(depth) });

/** {@link Whole}, {@link Unheld} */
export class Lists {
  static async fold(
    this: void,
    db: QueryCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    rows: readonly Logged[],
  ): Promise<Fold> {
    const fold = new Fold(kind);
    const put = (row: Row): void => {
      for (const [writer, counter] of row.frontier.entries)
        if (writer.hex !== row.writer.hex) fold.spend(writer, counter);
      fold.apply(row);
    };
    for await (const doc of db
      .query("fieldLists")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("slot", Routes.slot(path))))
      put(Row.decode(Bytes.of(doc.row)));
    for (const { row } of rows) {
      const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
      if (ops.length > 0)
        try {
          put(new Row(row.writer, row.counter, row.stamp, row.frontier, ops));
        } catch (error) {
          if (!(error instanceof EmbeddedError)) throw error;
          throw new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message: error.message });
        }
    }
    return fold;
  }

  static #under(this: void, op: Op, path: Path): boolean {
    return (
      op.path.length >= path.length &&
      path.every((step, at) => {
        const held = op.path[at];
        return held !== undefined && "key" in step && "key" in held && step.key === held.key;
      })
    );
  }

  static async store(
    this: void,
    db: MutationCtx["db"],
    field: string,
    path: Path,
    row: Row,
    seq: number,
  ): Promise<void> {
    const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
    if (ops.length === 0) return;
    const held = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
    await db.insert("fieldLists", {
      field,
      slot: Routes.slot(path),
      ts: db.vars.commitTs,
      seq,
      row: held.encode().slice().buffer,
    });
  }

  static value(this: void, fold: Fold, frontier: Frontier | undefined): Value {
    return fold.value(frontier);
  }
}
