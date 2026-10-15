import { ConvexError, type Value } from "convex/values";

import { EmbeddedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Diff } from "../../sequence/diff";
import { Writer } from "../../sequence/id";
import {
  type Edit,
  editBytes,
  positional,
  positionalEdits,
  type Record,
  recordCommands,
  writeMinted,
} from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Record as TextRecord } from "../../sequence/text/push";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { States } from "./states";

/** The run's write of one field, and the `B` it read there. */
export interface Written {
  readonly field: string;
  /** The field's kind; a text when absent. */
  readonly kind?: Kind | undefined;
  readonly base: Based;
  readonly written: Value;
}

/** One field's write as the sequencer will place it: the record's, or the run's own (Head). */
export interface Queued {
  readonly field: string;
  readonly base: number;
  /** The first clock a merged write mints; a Head's mints its Head writer's from 0. */
  readonly clock: number;
  readonly changes: Uint8Array;
  /** A text's: what the changes' deletes take from `B`. */
  readonly removed: string;
  readonly fixes?: ArrayBuffer | undefined;
  readonly needs: number;
}

/** How a record's run decided it, and the writes the sequencer is to place. */
export interface Compiled {
  readonly outcome: "merge" | "head" | "none";
  readonly queued: readonly Queued[];
}

/**
 * Model A (protocol §2.2, §4.4): the run's write of each field compiled against the `B` it read.
 * The record merges when every field it writes with a positional edit has a `B` with the root of
 * the view the record was authored on, every field's compile reproduces the edits the record
 * carries for it byte for byte, and no field the record does not carry is written: its edits
 * become canonical as authored.
 * Otherwise the run's writes stand (Head): each field's compile, minted under the record's Head
 * writer from clock 0 (`Writer.head`), so its ids are fixed before the sequencer places it, and
 * every field the record carries has a Head entry, an empty one where the run left it as `B` held
 * it, which its device waits for. A run that writes nothing a field does not already hold authors
 * nothing (`none`).
 * A record holds at most `recordCommands` commands across its fields: one that carries more, or
 * whose run compiles more, is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, which the push
 * settles the record as.
 */
export class Compile {
  static of(this: void, record: Record, writer: Writer, writes: readonly Written[]): Compiled {
    Compile.#bound(recordCommands(record));
    const carried = new Map<
      string,
      {
        readonly edits: readonly Edit[];
        readonly clock: number;
        readonly base: number;
        readonly view: Uint8Array | undefined;
      }
    >();
    let clock = record.clock;
    for (const write of record.fields) {
      carried.set(new TextDecoder().decode(write.field), {
        edits: positionalEdits(write.edits),
        clock,
        base: write.base,
        view: write.edits.kind === "positional" ? write.edits.view : undefined,
      });
      clock += writeMinted(write);
    }
    const compiled = writes.map((write) => {
      const held = carried.get(write.field);
      return { write, edits: Compile.edits(write, writer, held?.clock ?? clock) };
    });
    Compile.#bound(compiled.reduce((sum, { edits }) => sum + edits.length, 0));
    const authored = compiled.filter(({ edits }) => edits.length > 0);
    if (authored.length === 0) return { outcome: "none", queued: [] };
    const written = new Set(authored.map(({ write }) => write.field));
    // A positional edit names a place in the view it was authored on: equal bytes on a `B` that
    // is not that view (another root, or read at a later seq than the record's base, once the
    // field no longer keeps the state its device stood on) mean another place.
    const merged =
      [...carried.keys()].every((field) => written.has(field)) &&
      authored.every(({ write, edits }) => {
        const held = carried.get(write.field);
        const root = write.base.root;
        return (
          held !== undefined &&
          held.base === write.base.base &&
          (!held.edits.some(positional) ||
            (root !== undefined &&
              held.view !== undefined &&
              Bytes.equal(held.view, Bytes.of(root)))) &&
          Bytes.equal(editBytes(edits), editBytes(held.edits))
        );
      });
    if (merged)
      return {
        outcome: "merge",
        queued: authored.map(({ write, edits }) =>
          Compile.#queued(write, carried.get(write.field)?.clock ?? 0, edits),
        ),
      };
    const head = Writer.head(writer, record.counter);
    const queued = compiled
      .filter(({ write, edits }) => edits.length > 0 || carried.has(write.field))
      .map(({ write, edits }) =>
        Compile.#queued(write, 0, edits.length === 0 ? [] : Compile.edits(write, head, 0)),
      );
    const run = new Set(writes.map((write) => write.field));
    for (const [field, held] of carried)
      if (!run.has(field))
        queued.push({
          field,
          base: held.base,
          clock: 0,
          changes: editBytes([]),
          removed: "",
          needs: held.base,
        });
    return { outcome: "head", queued };
  }

  static #bound(this: void, commands: number): void {
    if (commands > LIMITS.recordCommands)
      throw new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: `a record holds more than ${LIMITS.recordCommands} commands`,
      });
  }

  static #queued(this: void, write: Written, clock: number, edits: readonly Edit[]): Queued {
    const text = write.base.text;
    const changes = editBytes(edits);
    return {
      field: write.field,
      base: write.base.base,
      clock,
      changes,
      removed: text === undefined ? "" : Diff.removed(text, TextRecord.parse(changes)),
      fixes: write.base.fixes,
      needs: write.base.needs,
    };
  }

  /**
   * The run's write of one field compiled against its `B`, minting `writer`'s clock from `clock`.
   * A write past a bound the record cannot hold (its commands, `fits`) is refused
   * `EMBEDDED_INADMISSIBLE` `limitExceeded`, which the push settles the record as.
   */
  static edits(this: void, write: Written, writer: Writer, clock: number): Edit[] {
    try {
      const text = write.base.text;
      if (text !== undefined) {
        if (typeof write.written !== "string")
          throw new ConvexError({
            code: "EMBEDDED_INVALID_ARGUMENT",
            message: `a text field ${write.field} was written a value that is not a string`,
          });
        return Diff.textChanges(text, write.written).map((change) => ({ path: [], change }));
      }
      if (write.kind === undefined || write.base.state === undefined)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: `the base of ${write.field} holds no state`,
        });
      const state = States.decode(write.kind, Bytes.of(write.base.state));
      return Diff.edits(state, write.written, writer, clock);
    } catch (error) {
      if (error instanceof EmbeddedError)
        throw new ConvexError({
          code: error.code,
          message: error.message,
          ...(error.refusal === undefined ? {} : { refusal: error.refusal }),
        });
      throw error;
    }
  }
}
