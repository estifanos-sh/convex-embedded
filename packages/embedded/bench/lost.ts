import type { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { Fold } from "../src/sequence/fold/field";
import { Row } from "../src/sequence/fold/row";
import { WRITER, Writer } from "../src/sequence/id";
import type { Kind } from "../src/sequence/schema";

const tail = makeFunctionReference<"query">("fieldlog:tail");

interface Tailed {
  readonly rows: readonly { readonly row: ArrayBuffer; readonly refused?: true }[];
  readonly cursor: unknown;
  readonly more: boolean;
}

/** A log row as a trace names it: who wrote it, its counter, its place in cursor order. */
export interface Named {
  readonly writer: string;
  readonly counter: number;
  readonly at: number;
}

/** What became of one lost marker in its field's log. */
export interface Cause {
  readonly marker: string;
  readonly cause: string;
  /** The row that inserted it; absent when no row of the log carries it. */
  readonly inserted?: Named & { readonly refused: boolean };
  /**
   * The row whose fold took it out, whether that row's frontier held the insert, and the first row
   * of its writer whose frontier did: an earlier one kept it, so its writer's view had shown it.
   */
  readonly removed?: Named & { readonly knew: boolean; readonly heldSince?: number };
}

/**
 * The bench's why-trace of lost keystrokes: a note's field log, read off the deployment from its
 * first row and folded in cursor order as a fresh device folds it, naming for each lost marker the
 * row that inserted it and the row after whose fold it no longer stands.
 */
export class LostTrace {
  private constructor(
    readonly causes: readonly Cause[],
    readonly rows: number,
    readonly unfolded: number,
  ) {}

  static async open(
    client: ConvexHttpClient,
    field: {
      readonly table: string;
      readonly id: string;
      readonly name: string;
      readonly kind: Kind;
    },
    lost: ReadonlyMap<number, string>,
    read: (ch: string) => number | undefined,
    owner: (marker: number) => string,
  ): Promise<LostTrace> {
    const ref = Lineage.ref(field.table, field.id, field.name);
    const fold = new Fold(field.kind, Fold.TOP);
    const labels = new Map<string, string>();
    const label = (hex: string): string =>
      labels.get(hex) ?? (hex.startsWith("02") ? "the deployment" : `replica ${hex.slice(2, 10)}`);
    const inserted = new Map<number, { row: Row; at: number; refused: boolean }>();
    const removed = new Map<number, { row: Row; at: number }>();
    const written = new Map<string, Row[]>();
    const shown = (): Set<number> => {
      const value: unknown = fold.value(undefined);
      const text =
        typeof value === "string"
          ? value
          : typeof value === "object" && value !== null && "text" in value
            ? String(value.text)
            : "";
      const held = new Set<number>();
      for (const ch of text) {
        const at = read(ch);
        if (at !== undefined) held.add(at);
      }
      return held;
    };
    let before = new Set<number>();
    let cursor: unknown = null;
    let at = 0;
    let unfolded = 0;
    for (;;) {
      const page = (await client.query(tail, { field: ref, cursor })) as Tailed | null;
      if (page === null) break;
      for (const held of page.rows) {
        const bytes = new Uint8Array(held.row);
        const row = Row.named(bytes, written.get(new Writer(bytes.slice(0, WRITER)).hex)?.at(-1));
        if (row === undefined) {
          unfolded += 1;
          at += 1;
          continue;
        }
        const own = written.get(row.writer.hex) ?? [];
        own.push(row);
        written.set(row.writer.hex, own);
        for (const { form } of row.ops)
          if (form.kind === "insert")
            for (const ch of form.text) {
              const typed = read(ch);
              if (typed === undefined) continue;
              if (!labels.has(row.writer.hex)) labels.set(row.writer.hex, owner(typed));
              if (lost.has(typed) && !inserted.has(typed))
                inserted.set(typed, { row, at, refused: held.refused === true });
            }
        try {
          if (held.refused === true) fold.spend(row.writer, row.counter);
          else if (!fold.holds(row.writer, row.counter)) fold.apply(row);
        } catch {
          unfolded += 1;
        }
        const after = shown();
        for (const typed of lost.keys())
          if (before.has(typed) && !after.has(typed) && !removed.has(typed))
            removed.set(typed, { row, at });
        before = after;
        at += 1;
      }
      if (!page.more || page.cursor === cursor) break;
      cursor = page.cursor;
    }
    const causes = [...lost].map(([typed, name]): Cause => {
      const put = inserted.get(typed);
      const took = removed.get(typed);
      const knew =
        put !== undefined &&
        took !== undefined &&
        took.row.frontier.get(put.row.writer) >= put.row.counter;
      const heldSince =
        put === undefined || took === undefined
          ? undefined
          : written
              .get(took.row.writer.hex)
              ?.find((row) => row.frontier.get(put.row.writer) >= put.row.counter)?.counter;
      const cause =
        put === undefined
          ? "no row of the log carries it: the write never landed"
          : put.refused
            ? `its row (${label(put.row.writer.hex)} #${put.row.counter}) was refused`
            : took === undefined
              ? before.has(typed)
                ? "the log's fold still holds it: the row's rendering dropped it"
                : "inserted, but no fold of the log ever showed it"
              : `${label(took.row.writer.hex)}'s row #${took.row.counter} removed it, ${
                  knew ? "its frontier holding the insert" : "its frontier not holding the insert"
                }${
                  heldSince !== undefined && heldSince < took.row.counter
                    ? `, its writer's row #${heldSince} holding it first`
                    : knew
                      ? ", the first of its writer's rows to hold it"
                      : ""
                }${took.row.writer.hex === put.row.writer.hex ? " (its own writer)" : ""}`;
      return {
        marker: name,
        cause,
        ...(put === undefined
          ? {}
          : {
              inserted: {
                writer: label(put.row.writer.hex),
                counter: put.row.counter,
                at: put.at,
                refused: put.refused,
              },
            }),
        ...(took === undefined
          ? {}
          : {
              removed: {
                writer: label(took.row.writer.hex),
                counter: took.row.counter,
                at: took.at,
                knew,
                ...(heldSince === undefined ? {} : { heldSince }),
              },
            }),
      };
    });
    return new LostTrace(causes, at, unfolded);
  }
}
