/**
 * What one hosted write appending to a list costs the deployment at the list's size: a list of `n`
 * maps a hosted writer started, then one hosted read of it and one hosted write appending `APPEND`
 * items, over the in-memory deployment (`deployment.ts`), as a mutation no device ran reads and
 * writes a field (`Hosted`). Counted are the item containers restored (`Mapping.open`), the digests
 * taken (`Hasher.finish`), the documents and bytes read and the bytes V8 allocated. The read hands
 * the run the whole value, which is the list's size, so it restores and reads each item once; the
 * write past it may not grow with the list.
 */
import { getHeapStatistics } from "node:v8";

import type { Value } from "convex/values";

import { Hasher } from "../../src/lib/digest";
import { Base } from "../../src/component/sequenced/base";
import { Fields } from "../../src/component/sequenced/fields";
import { Hosted } from "../../src/component/sequenced/hosted";
import { Rendered } from "../../src/component/sequenced/rendered";
import { Writes } from "../../src/component/sequenced/writes";
import type { MutationCtx } from "../../src/component/server";
import type { Based } from "../../src/component/sequenced/answers";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Mapping } from "../../src/sequence/v2/keyed";
import { Deployment, Spent } from "./deployment";

/** What one hosted append spent. */
export interface Appended {
  readonly restores: number;
  readonly hashes: number;
  /** The restores, digests and documents read of the write alone, after the read handed the value over. */
  readonly written: {
    readonly restores: number;
    readonly hashes: number;
    readonly documents: number;
  };
  /** Bytes allocated per item of the list. */
  readonly bytes: number;
  /** Documents the read and the write read, as Convex counts them. */
  readonly documents: number;
  /** Bytes the read and the write read. */
  readonly read: number;
}

const KIND: Kind = {
  kind: "map",
  fields: [["list", { kind: "list", item: { kind: "map", fields: [] } }]],
};
const FIELD = "kinds|k1|nested";
const PLACE = { table: "kinds", rowId: "k1", field: "nested" };
const APPEND = 10;

const items = (from: number, count: number): Value[] =>
  Array.from({ length: count }, (_, at) => ({ n: from + at, v: (from + at) % 250 }));

/** V8's bytes allocated since the process started. */
function allocated(): number {
  const stats: object = getHeapStatistics();
  if (!("total_allocated_bytes" in stats) || typeof stats.total_allocated_bytes !== "number")
    throw new Error("this Node counts no allocated bytes");
  return stats.total_allocated_bytes;
}

export class HostedCost {
  static async append(this: void, n: number): Promise<Appended> {
    const deployment = new Deployment();
    const hosted = new Hosted(FIELD, KIND);
    await deployment.run("seed", async (ctx: MutationCtx) => {
      const start = Writes.empty(FIELD, KIND, PLACE);
      await hosted.write(ctx, Base.empty(KIND), { list: items(0, n) }, start, true, undefined);
      await new Writes(ctx.db).ensure();
    });
    const shown = await deployment.run("shown", async (ctx: MutationCtx) => {
      const head = await new Fields(ctx.db).at(PLACE.table, PLACE.rowId, PLACE.field);
      return head === null ? undefined : await new Rendered(ctx.db).shown(head);
    });
    const list = Values.object(shown.result?.value)?.["list"];
    if (!Array.isArray(list) || list.length !== n) throw new Error("the seed rendered no list");
    const written = { list: [...list, ...items(n, APPEND)] };
    const open = Mapping.open;
    const finish = Hasher.prototype.finish;
    let restores = 0;
    let hashes = 0;
    let after = { restores: 0, hashes: 0, documents: 0 };
    Mapping.open = (view, nested) => {
      restores += 1;
      return open(view, nested);
    };
    Hasher.prototype.finish = function (this: Hasher): Uint8Array {
      hashes += 1;
      return finish.call(this);
    };
    const before = allocated();
    const spent = new Spent();
    try {
      const { result: read, spent: reading } = await deployment.run(
        "read",
        async (ctx: MutationCtx): Promise<Based> =>
          await hosted.read(
            ctx.db,
            new Base(ctx.db, undefined),
            await new Fields(ctx.db).row(FIELD),
          ),
      );
      spent.add(reading);
      const [restored, hashed] = [restores, hashes];
      const { result: placed, spent: writing } = await deployment.run("write", (ctx: MutationCtx) =>
        hosted.write(ctx, read, written, undefined, false, undefined),
      );
      spent.add(writing);
      if (!placed) throw new Error("the append placed nothing");
      after = {
        restores: restores - restored,
        hashes: hashes - hashed,
        documents: writing.documentsRead,
      };
    } finally {
      Mapping.open = open;
      Hasher.prototype.finish = finish;
    }
    return {
      restores,
      hashes,
      written: after,
      bytes: Math.round((allocated() - before) / n),
      documents: spent.documentsRead,
      read: spent.bytesRead,
    };
  }
}
