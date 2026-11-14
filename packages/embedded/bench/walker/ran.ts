import { ConvexError } from "convex/values";

import { viewed } from "../../src/component/fields";
import { Meter } from "../../src/component/meter";
import type { QueryCtx } from "../../src/component/server";
import { Bytes } from "../../src/component/sequenced/bytes";
import { Handed } from "../../src/component/sequenced/handed";
import { Log } from "../../src/component/sequenced/log";
import { Tail } from "../../src/component/sequenced/tail";
import { stamp, Writing } from "../../src/component/sequenced/writing";
import { Writer } from "../../src/sequence/id";

type Asked = Parameters<typeof viewed>[2];
type Seen = Awaited<ReturnType<typeof viewed>>;

export interface Logged {
  readonly writer: ArrayBuffer;
  readonly at: bigint;
  readonly records: readonly {
    readonly asks: number;
    readonly counter: number;
    readonly clock: number;
    readonly minted: number;
    readonly seq: number;
    readonly inserting: readonly string[];
  }[];
}

export class Ran {
  static async run(
    this: void,
    store: object,
    fields: readonly Asked[],
    { writer, at, records }: Logged,
  ): Promise<{ fields: Seen[]; ended?: string }> {
    const ctx: Pick<QueryCtx, "db" | "meta"> = {
      db: Reflect.get(store, "db"),
      meta: Reflect.get(store, "meta"),
    };
    const seen: Seen[] = [];
    let ended: string | undefined;
    const author = new Writer(Bytes.of(writer));
    const handed = new Map<string, Handed>();
    const current = ctx.meta.getSnapshotTs() === at;
    let before = Meter.UNREAD;
    let next = 0;
    for (const [index, record] of records.entries()) {
      const asks = fields.slice(next, next + record.asks);
      next += record.asks;
      const own = new Set(record.inserting);
      const answered: Seen[] = [];
      const deltas = new Map<string, Handed>();
      let stands = current;
      let admits = true;
      for (const ask of asks) {
        const tail = handed.get(ask.field)?.wire ?? ask.tail;
        const view = await viewed(
          ctx,
          false,
          { ...ask, ...(tail === undefined ? {} : { tail }) },
          own,
        );
        const after = await Meter.read(ctx.meta);
        const read = {
          databaseQueries: after.databaseQueries - before.databaseQueries,
          documentsRead: after.documentsRead - before.documentsRead,
          bytesRead: after.bytesRead - before.bytesRead,
        };
        before = after;
        const why = !current
          ? "snapshot"
          : ask.row === undefined
            ? "row"
            : !view.started
              ? "unstarted"
              : view.adopted !== undefined
                ? "adopted"
                : view.differs === true
                  ? "differs"
                  : view.unstated
                    ? "unstated"
                    : view.lagged
                      ? "lagged"
                      : view.below
                        ? "below"
                        : view.full
                          ? "full"
                          : undefined;
        if (stands && why !== undefined) ended ??= `${index}:${why}`;
        stands &&= why === undefined;
        const held = Tail.slim(new Handed(tail).merge(view.tail).wire, author.hex);
        if (stands && ask.row !== undefined)
          try {
            const row = Writing.admit(
              ask.row,
              author,
              record.counter + 1,
              record.clock,
              record.minted,
              stamp(at),
            );
            const pushed = Tail.decode(held);
            pushed.logged(
              Log.closed(row, await Log.prior(ctx.db, ask.field, row, pushed.rows)),
              record.seq,
            );
            deltas.set(ask.field, new Handed(tail).merge(view.tail).merge(pushed.delta));
          } catch (error) {
            if (!(error instanceof ConvexError)) throw error;
            ended ??= `${index}:admit`;
            admits = false;
          }
        answered.push({ ...view, read, handed: held });
      }
      if (!admits || (!stands && index > 0)) break;
      seen.push(...answered);
      if (!stands) break;
      for (const [field, delta] of deltas) handed.set(field, delta);
    }
    return ended === undefined ? { fields: seen } : { fields: seen, ended };
  }
}
