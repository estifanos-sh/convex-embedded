/**
 * A query's collaborative rows read one at a time (the audit's C5): the nested
 * `sequencer.render` calls a run makes for `rows` rows of a table with a collaborative field, read
 * by `Promise.all` over `ctx.db.get`, past the fewest calls the rows fit in, `LIMITS.arrayItems`
 * rows a call. A `for await` over the table
 * is not gated: it stays one call a row, since Convex's read set covers only the rows a stream has
 * yielded and a read ahead would widen it ({@link Batch}, {@link Stream}).
 */
import { Capture } from "../../src/server/capture";
import { Meter } from "../../src/component/meter";
import { Heads } from "../../src/server/heads";
import type { Installation } from "../../src/server/installation";
import { LIMITS } from "../../src/lib/limits";
import { DocumentSize } from "../../src/lib/size";
import { Spent } from "./deployment";
import type { Batch, Stream } from "../../../../docs/spec/fields/feeds.yaml";

export class RowsCost {
  static async run(rows: number): Promise<number> {
    const ids = Array.from({ length: rows }, (_, at) => `notes|${at}`);
    const docs = new Map(ids.map((id, at) => [id, { _id: id, _creationTime: at, title: id }]));
    const render = Symbol("render");
    const installation = {
      tableNames: ["notes"],
      placements: { remoteTables: [], merge: { notes: ["body"] } },
      mergeFields: new Map([["notes", new Map([["body", { kind: "text" }]])]]),
      kinds: new Map([["notes", new Map([["body", "text"]])]]),
      walks: new Map(),
      component: { sequencer: { render } },
    } as unknown as Installation;
    let calls = 0;
    const spent = new Spent();
    const ctx = {
      db: {
        normalizeId: (_table: string, id: string) => (docs.has(id) ? id : null),
        get: async (_table: string, id: string) => {
          const doc = docs.get(id) ?? null;
          spent.databaseQueries += 1;
          if (doc !== null) {
            spent.documentsRead += 1;
            spent.bytesRead += DocumentSize.measure(doc, 32);
          }
          return doc;
        },
      },
      meta: { getTransactionMetrics: async () => spent.metrics(0) },
      auth: { getUserIdentity: async () => null },
      runQuery: async (reference: unknown, args: { rows: { rowId: string }[] }) => {
        if (reference === render) calls += 1;
        spent.databaseQueries += 1;
        spent.documentsRead += args.rows.length;
        return {
          used: Meter.usage(spent.metrics(0)),
          rows: args.rows.map(({ rowId }) => ({
            lineage: rowId,
            fields: [{ field: "body", ref: `ref|${rowId}`, seq: 1, value: rowId }],
          })),
        };
      },
    };
    const heads = new Heads(ctx as never, installation);
    const capture = new Capture(ctx as never, installation, undefined, heads);
    await Promise.all(ids.map((id) => capture.get("notes", id as never)));
    return calls - Math.ceil(rows / LIMITS.arrayItems);
  }
}
