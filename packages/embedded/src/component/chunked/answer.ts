/**
 * What a device and a settle read of a chunked field, each a query that writes nothing:
 *
 * - the chunk answer (build5.md §2.3, §2.4): the control's version, the row's version and digest it
 *   read, and the chunks that differ from the device's version, adopted per `adopt(control
 *   version, row value)`, or "no control" for an unstarted field;
 * - the status of a (writer, field): its first own row by `first()` on `by_own`, so Convex records
 *   the range only to that row and a later row of the field re-runs nothing (build5.md §3, wfold.md
 *   6a): the row's first counter, and the last a narrowed fold folded of it;
 * - a writer's markers, one range by writer;
 * - the settle's driving read: the control's owner chain and the oldest unfolded row, on a stale
 *   snapshot.
 */
import { Field } from "./field";
import type { Doc } from "../server";
import { Records } from "./records";
import type { Reads } from "./store";
import { type Cursor, UNFOLDED, type Version, Versions } from "./version";

export type Chunks =
  | { readonly kind: "unstarted" }
  | {
      readonly kind: "started";
      readonly control: Version;
      readonly row: { readonly version?: Version; readonly digest: string };
      readonly router: Uint8Array;
      readonly chunks: readonly { readonly inc: number; readonly chunk: Uint8Array }[];
      /** Whether the answer adopted an outside write. */
      readonly adopted: boolean;
    };

export interface Status {
  readonly counter: number;
  readonly through?: number;
}

export interface Driving {
  readonly control?: {
    readonly job?: string;
    readonly bound?: bigint;
    readonly cursor: Cursor;
    readonly table: string;
    readonly rowId: string;
    readonly name: string;
    readonly wedge?: { readonly code: string; readonly digest: string };
  };
  readonly oldest?: { readonly ts: bigint; readonly wake?: string; readonly seq: number };
  readonly snapshot: bigint;
}

export class Answers {
  constructor(private readonly reads: Reads) {}

  /** `version`: the device's control version, absent for a device holding none of the field. A
   * version is an identity, so a device whose counter is not behind the control's takes every
   * chunk. */
  async chunks(
    field: string,
    value: string,
    entry: Version | undefined,
    version?: Version,
  ): Promise<Chunks> {
    const held = await Field.open(this.reads, field, true);
    if (held === undefined) return { kind: "unstarted" };
    const control = held.control;
    const adopted = (await held.adopted(value)).length > 0;
    const since =
      version === undefined || adopted || version.counter >= control.version.counter
        ? -1
        : version.counter;
    const chunks: { inc: number; chunk: Uint8Array }[] = [];
    if (!Versions.equal(version, control.version) || adopted)
      for (const each of held.router.entries)
        if (each.version > since)
          chunks.push({ inc: each.inc, chunk: (await held.load(each.inc)).encode() });
    return {
      kind: "started",
      control: control.version,
      row: { ...(entry === undefined ? {} : { version: entry }), digest: Versions.digest(value) },
      router: Field.router(held.router),
      chunks,
      adopted,
    };
  }

  async status(writer: string, field: string): Promise<Status | undefined> {
    const row = await this.reads.status(field, writer);
    if (row === null) return undefined;
    const counter = Records.decode(row.records).first;
    return row.through === undefined ? { counter } : { counter, through: row.through };
  }

  markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return this.reads.markers(writer);
  }

  async driving(field: string): Promise<Driving> {
    const control = await this.reads.head(field);
    const oldest = await this.reads.oldest(field, control?.cursor ?? UNFOLDED);
    const out: {
      control?: Driving["control"];
      oldest?: Driving["oldest"];
      snapshot: bigint;
    } = { snapshot: this.reads.snapshot };
    if (control !== null) {
      const bound = typeof control.bound === "bigint" ? control.bound : undefined;
      out.control = {
        ...(control.job === undefined ? {} : { job: control.job }),
        ...(bound === undefined ? {} : { bound }),
        cursor: control.cursor,
        table: control.table,
        rowId: control.rowId,
        name: control.name,
        ...(control.wedge === undefined ? {} : { wedge: control.wedge }),
      };
    }
    if (oldest !== null && typeof oldest.ts === "bigint")
      out.oldest = {
        ts: oldest.ts,
        seq: oldest.seq,
        ...(oldest.wake === undefined ? {} : { wake: oldest.wake }),
      };
    return out;
  }
}
