/**
 * The push's log of a call (build3.md §1, build5.md §3, §4.2, wfold.md 6a): one row document a
 * field its hold did not fold ({@link Holding}), insert-only, naming the wake its call scheduled,
 * and its writer's status entry while it is
 * the writer's first; the writer's forgotten markers deleted by id, each one the call's stale check
 * saw, so the transaction reads no marker range and meets no fold inserting another; and the
 * deployment's counter for the writer and the newest counter it logged written into its admission
 * row, which the push holds already; and the writer's `S` once each row applied, which its next
 * call's check reads in place of its rows ({@link Applied}). Nothing shared is read or written,
 * but the window's adoption log by a row whose view adopted past it ({@link Adopted}).
 */
import { ConvexError } from "convex/values";

import { inadmissible } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import type { Id } from "../server";
import { Adoptions, type Logging as Adoption } from "./adoptions";
import type { Kept } from "./applied";
import { type Store } from "./store";
import type { Pair } from "./version";
import type { Adopted, Applied, Behind, Holding } from "../../../../../docs/spec/fields/log.yaml";

export interface Logging {
  readonly writer: string;
  readonly rows: readonly {
    readonly field: string;
    /** The field's row's hosted id. */
    readonly rowId: string;
    readonly records: ArrayBuffer;
    /** The counter of the row's last record. */
    readonly last: number;
    readonly wake: string;
    readonly pair?: Pair;
    readonly seed?: string;
    /** The writer's `S` once the row's records applied, which the log keeps beside it. */
    readonly kept?: Kept;
    readonly principal?: string;
    /** The control version counter the call's view stood on where it adopted an outside write
     * ({@link Adopted}). */
    readonly stood?: number;
    /** How many of the window's adoptions that view stood on, where more than one. */
    readonly level?: number;
    /** The adoption that view derived past the window's log, which the row's commit logs. */
    readonly adoption?: Adoption;
  }[];
  /** Markers whose refusals a fence made durable, all of whose counters `acked` covers (build4.md
   * §2). */
  readonly forget: readonly Id<"chunkMarkers">[];
  /** The deployment's counter after the call's corrections. */
  readonly deployed?: number;
  /** The newest counter of the call's records whose rows its hold folded, which it never logs
   * ({@link Holding}): its writer's `logged` counts them as it counts logged rows ({@link Behind}). */
  readonly held?: number;
  /** The newest counter the writer's admission row named on the stale snapshot the call's view
   * trusted, `null` for none, and the state's stamp there: the transaction reads both again here,
   * and a call whose view predated its writer's last call, or a reset, rolls back whole
   * ({@link Behind}). */
  readonly trusted?: { readonly logged: number | null; readonly stamp: string };
}

export class Log {
  constructor(private readonly store: Store) {}

  /** `stamp`: the state's stamp in the transaction, read where the call trusted a view. */
  async write(logging: Logging, stamp?: string): Promise<Id<"chunkRows">[]> {
    if (
      logging.trusted !== undefined &&
      (logging.trusted.stamp !== stamp ||
        ((await this.store.admission(logging.writer))?.logged ?? null) !== logging.trusted.logged)
    )
      throw new ConvexError({ embeddedUnread: true });
    const adoptions = new Adoptions(this.store);
    for (const row of logging.rows)
      if (
        row.adoption !== undefined &&
        (row.stood === undefined ||
          !(await adoptions.log(
            { field: row.field, rowId: row.rowId },
            row.stood,
            (row.level ?? 1) - 1,
            row.adoption,
          )))
      )
        throw new ConvexError({ embeddedUnread: true });
    const ids: Id<"chunkRows">[] = [];
    const seqs = new Map<string, number>();
    for (const row of logging.rows) {
      const seq = seqs.get(row.field) ?? 0;
      seqs.set(row.field, seq + 1);
      const logged = {
        field: row.field,
        rowId: row.rowId,
        ts: this.store.commit,
        seq,
        writer: logging.writer,
        records: row.records,
        wake: row.wake,
        ...(row.pair === undefined ? {} : { pair: row.pair }),
        ...(row.seed === undefined ? {} : { seed: row.seed }),
        ...(row.principal === undefined ? {} : { principal: row.principal }),
        ...(row.stood === undefined ? {} : { stood: row.stood }),
        ...(row.level === undefined ? {} : { level: row.level }),
      };
      const crossed = DocumentSize.refusal(DocumentSize.measure(logged, LIMITS.longestId));
      if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
      const id = await this.store.insert("chunkRows", logged);
      ids.push(id);
      if (row.kept !== undefined) await this.#keep(row, logging.writer, id, row.kept);
    }
    for (const id of logging.forget) {
      const marker = await this.store.marker(id);
      if (marker !== null && marker.writer === logging.writer)
        await this.store.delete("chunkMarkers", id);
    }
    let logged = logging.held;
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

  /** {@link Applied}: the writer's kept `S` of `field`, through its row `row`. */
  async #keep(
    { field, rowId }: { readonly field: string; readonly rowId: string },
    writer: string,
    row: Id<"chunkRows">,
    kept: Kept,
  ): Promise<void> {
    const held = await this.store.applied(field, writer);
    if (held === null)
      await this.store.insert("chunkApplied", { field, rowId, writer, row, ...kept });
    else await this.store.patch("chunkApplied", held._id, { row, ...kept });
  }
}
