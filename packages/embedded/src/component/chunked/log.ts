/** {@link Hold} {@link Applied} */
import { ConvexError, type CommitTsPlaceholder } from "convex/values";

import { commitTsPlaceholder } from "../../lib/commit";
import { inadmissible } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import type { Id } from "../server";
import type { Kept } from "./applied";
import type { Fields, Patch, Receipted, Store } from "./store";
import type { Pair } from "./version";
import type { Applied, Behind, Cursor, Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

export interface Entry {
  readonly writer: string;
  readonly rows: readonly {
    readonly field: string;
    readonly rowId: string;
    readonly name: string;
    readonly records: ArrayBuffer;
    readonly last: number;
    /** {@link Cursor} */
    readonly seq: number;
    readonly wake?: string;
    readonly pair?: Pair;
    readonly seed?: string;
    readonly kept?: Kept;
    readonly principal?: string;
  }[];
  readonly forget: readonly Id<"chunkMarkers">[];
  readonly deployed?: number;
  /** {@link Hold} {@link Behind} */
  readonly held?: number;
  /** {@link Behind} */
  readonly trusted?: { readonly logged: number | null; readonly stamp: string };
}

/** {@link Hold} */
export type Marked = Pick<Entry["rows"][number], "field" | "rowId" | "last">;

export type Marks = Omit<Entry, "rows"> & { readonly rows: readonly Marked[] };

/** {@link Behind} */
export type Logged = Pick<Fields<"admissions">, "deployed" | "logged">;

/** {@link Behind} */
export interface Admitted<R extends Logged> extends Receipted {
  admitted(writer: string): Promise<R | null>;
  owe(writer: string, row: R | null, held: Patch<"admissions">): Promise<void>;
}

export class Log<R extends Logged> {
  constructor(
    private readonly store: Store,
    private readonly admissions: Admitted<R>,
  ) {}

  async write(logging: Entry, stood = true): Promise<Id<"chunkRows">[]> {
    await this.mark(logging, stood);
    return await this.insert(logging.writer, logging.rows);
  }

  /** {@link Hold} */
  async mark(logging: Marks, stood = true): Promise<void> {
    if (
      logging.trusted !== undefined &&
      (!stood ||
        ((await this.admissions.admitted(logging.writer))?.logged ?? null) !==
          logging.trusted.logged)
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
    const admission = await this.admissions.admitted(logging.writer);
    const held = {
      ...(logging.deployed === undefined ? {} : { deployed: logging.deployed }),
      ...(logged === undefined ? {} : { logged }),
    };
    if (
      admission === null ||
      (held.deployed !== undefined && admission.deployed !== held.deployed) ||
      (held.logged !== undefined && admission.logged !== held.logged)
    )
      await this.admissions.owe(logging.writer, admission, held);
  }

  async insert(writer: string, rows: Entry["rows"]): Promise<Id<"chunkRows">[]> {
    const ids: Id<"chunkRows">[] = [];
    for (const row of rows)
      ids.push(
        await this.store.insert("chunkRows", Log.document(writer, row, row.seq, this.store.commit)),
      );
    return ids;
  }

  /** {@link Applied} */
  static document(
    this: void,
    writer: string,
    row: Entry["rows"][number],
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
      ...(row.wake === undefined ? {} : { wake: row.wake }),
      ...(row.pair === undefined ? {} : { pair: row.pair }),
      ...(row.seed === undefined ? {} : { seed: row.seed }),
      ...(row.principal === undefined ? {} : { principal: row.principal }),
    };
    const crossed = DocumentSize.refusal(DocumentSize.measure(logged, LIMITS.longestId));
    if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
    const kept = row.kept === undefined ? undefined : { ...logged, kept: row.kept };
    return kept !== undefined &&
      DocumentSize.refusal(DocumentSize.measure(kept, LIMITS.longestId)) === undefined
      ? kept
      : logged;
  }

  /** {@link Replay} */
  static bytes(
    this: void,
    writer: string,
    row: Omit<Entry["rows"][number], "wake" | "seq">,
  ): number {
    const wake = "0".repeat(LIMITS.longestId);
    return DocumentSize.measure(
      Log.document(writer, { ...row, wake, seq: 0 }, 0, commitTsPlaceholder),
      LIMITS.longestId,
    );
  }
}
