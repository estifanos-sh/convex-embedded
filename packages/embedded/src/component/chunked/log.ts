/**
 * The push's log of a call (build3.md §1, build5.md §3, §4.2): one row document a field, each beside
 * its own stub, insert-only, naming the wake its call scheduled; the writer's forgotten markers
 * deleted by id, each one the call's stale check saw, so the transaction reads no marker range and
 * meets no fold inserting another; and the deployment's counter for the writer and the newest
 * counter it logged written into its admission row, which the push holds already. Nothing shared
 * is read or written.
 */
import type { Id } from "../server";
import { type Store } from "./store";
import type { Pair } from "./version";

export interface Logging {
  readonly writer: string;
  readonly rows: readonly {
    readonly field: string;
    readonly table: string;
    readonly records: ArrayBuffer;
    readonly counter: number;
    readonly last: number;
    readonly wake: string;
    readonly pair?: Pair;
    readonly seed?: string;
  }[];
  /** Markers whose refusals a fence made durable, all of whose counters `acked` covers (build4.md
   * §2). */
  readonly forget: readonly Id<"chunkMarkers">[];
  /** The deployment's counter after the call's corrections. */
  readonly deployed?: number;
  readonly hosted?: true;
}

export class Log {
  constructor(private readonly store: Store) {}

  async write(logging: Logging): Promise<Id<"chunkRows">[]> {
    const ids: Id<"chunkRows">[] = [];
    const seqs = new Map<string, number>();
    for (const row of logging.rows) {
      const seq = seqs.get(row.field) ?? 0;
      seqs.set(row.field, seq + 1);
      const stub =
        logging.hosted === true
          ? undefined
          : await this.store.insert("chunkStubs", {
              writer: logging.writer,
              field: row.field,
              counter: row.counter,
            });
      ids.push(
        await this.store.insert("chunkRows", {
          field: row.field,
          table: row.table,
          ts: this.store.commit,
          seq,
          writer: logging.writer,
          counter: row.counter,
          last: row.last,
          records: row.records,
          wake: row.wake,
          ...(stub === undefined ? {} : { stub }),
          ...(row.pair === undefined ? {} : { pair: row.pair }),
          ...(row.seed === undefined ? {} : { seed: row.seed }),
          ...(logging.hosted === true ? { hosted: true as const } : {}),
        }),
      );
    }
    for (const id of logging.forget) {
      const marker = await this.store.marker(id);
      if (marker !== null && marker.writer === logging.writer)
        await this.store.delete("chunkMarkers", id);
    }
    let logged: number | undefined;
    if (logging.hosted !== true)
      for (const row of logging.rows) logged = Math.max(logged ?? row.last, row.last);
    if (logging.deployed === undefined && logged === undefined) return ids;
    const admission = await this.store.admission(logging.writer);
    const held = {
      ...(logging.deployed === undefined ? {} : { deployed: logging.deployed }),
      ...(logged === undefined ? {} : { logged }),
    };
    if (admission === null)
      await this.store.insert("admissions", {
        writer: logging.writer,
        clock: 0,
        readyThrough: 0,
        ...held,
      });
    else if (
      (held.deployed !== undefined && admission.deployed !== held.deployed) ||
      (held.logged !== undefined && admission.logged !== held.logged)
    )
      await this.store.patch("admissions", admission._id, held);
    return ids;
  }
}
