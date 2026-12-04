/**
 * The push's log of a call (build3.md §1, build5.md §3, §4.2, wfold.md 6a): one row document a
 * field its hold did not fold ({@link Holding}), insert-only, naming the wake its call scheduled,
 * and its writer's status entry while it is
 * the writer's first; the writer's forgotten markers deleted by id, each one the call's stale check
 * saw, so the transaction reads no marker range and meets no fold inserting another; and the
 * deployment's counter for the writer and the newest counter it logged written into its admission
 * row, which the push holds already; and the writer's `S` once each row applied, kept on the row,
 * which its next call's check reads in place of its rows ({@link Applied}). Nothing shared is read or written,
 * but the window's adoption log by a row whose view adopted past it ({@link Adopted}).
 */
import { ConvexError, type CommitTsPlaceholder } from "convex/values";

import { commitTsPlaceholder } from "../../lib/commit";
import { inadmissible } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import type { Id } from "../server";
import { Adoptions, type Logging as Adoption } from "./adoptions";
import type { Kept } from "./applied";
import { type Store } from "./store";
import type { Pair } from "./version";
import type {
  Adopted,
  Applied,
  Behind,
  Cursor,
  Holding,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

export interface Logging {
  readonly writer: string;
  readonly rows: readonly {
    readonly field: string;
    /** The field's row's hosted id. */
    readonly rowId: string;
    /** The field's name in its row. */
    readonly name: string;
    readonly records: ArrayBuffer;
    /** The counter of the row's last record. */
    readonly last: number;
    /** Its key in its transaction: the counter of the call's first record it holds plus one, beside
     * a hosted row a record of the call logged ({@link Cursor}). */
    readonly seq: number;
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

/** What a log's marks take of its rows: their records' counters and the adoptions their views
 * derived ({@link Adopted}). */
export type Marked = Pick<
  Logging["rows"][number],
  "field" | "rowId" | "last" | "stood" | "level" | "adoption"
>;

/** {@link Logging} but the rows it inserts: what a call's log writes whatever its hold folds. */
export type Marks = Omit<Logging, "rows"> & { readonly rows: readonly Marked[] };

export class Log {
  constructor(private readonly store: Store) {}

  /** `stood`: whether the state stands at the stamp the call's trusted view read. */
  async write(logging: Logging, stood = true): Promise<Id<"chunkRows">[]> {
    await this.mark(logging, stood);
    return await this.insert(logging.writer, logging.rows);
  }

  /** What the log writes whatever its hold folds, so the hold measures it as it writes it
   * ({@link Holding}): the trusted view checked again, the rows' adoptions, the forgotten markers
   * and the writer's admission row, `held` the newest counter of every row the call logged or
   * held. */
  async mark(logging: Marks, stood = true): Promise<void> {
    if (
      logging.trusted !== undefined &&
      (!stood ||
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
    for (const id of logging.forget) {
      const marker = await this.store.marker(id);
      if (marker !== null && marker.writer === logging.writer)
        await this.store.delete("chunkMarkers", id);
    }
    let logged = logging.held;
    for (const row of logging.rows) logged = Math.max(logged ?? row.last, row.last);
    if (logging.deployed === undefined && logged === undefined) return;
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
  }

  /** Each of `rows` inserted, one document a row, as {@link Log.document} spells it. */
  async insert(writer: string, rows: Logging["rows"]): Promise<Id<"chunkRows">[]> {
    const ids: Id<"chunkRows">[] = [];
    for (const row of rows)
      ids.push(
        await this.store.insert("chunkRows", Log.document(writer, row, row.seq, this.store.commit)),
      );
    return ids;
  }

  /** The document `row` is logged as, with its kept state where that still fits a document: a
   * row its kept state would take past a document's bytes goes without it, and the next check
   * then reads the writer's rows, as it does for a row logged with none. */
  static document(
    this: void,
    writer: string,
    row: Logging["rows"][number],
    seq: number,
    ts: CommitTsPlaceholder,
  ) {
    const logged = {
      field: row.field,
      rowId: row.rowId,
      name: row.name,
      ts,
      seq,
      writer,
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
    const kept = row.kept === undefined ? undefined : { ...logged, kept: row.kept };
    return kept !== undefined &&
      DocumentSize.refusal(DocumentSize.measure(kept, LIMITS.longestId)) === undefined
      ? kept
      : logged;
  }

  /** {@link Replay}: the bytes Convex counts {@link insert}'s write of `row` at, its id and its
   * wake's at the longest an id spells, before the call schedules the wake it names. */
  static bytes(
    this: void,
    writer: string,
    row: Omit<Logging["rows"][number], "wake" | "seq">,
  ): number {
    const wake = "0".repeat(LIMITS.longestId);
    return DocumentSize.measure(
      Log.document(writer, { ...row, wake, seq: 0 }, 0, commitTsPlaceholder),
      LIMITS.longestId,
    );
  }
}
