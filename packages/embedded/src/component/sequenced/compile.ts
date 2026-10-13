import { ConvexError, type Value } from "convex/values";

import { EmbeddedError } from "../../lib/error";
import { Diff } from "../../sequence/diff";
import { Writer } from "../../sequence/id";
import { type Edit, editBytes, type Record, writeMinted } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Record as TextRecord } from "../../sequence/text/push";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { Remap } from "./remap";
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
  /** The first clock a merged write mints. */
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
 * Model A (protocol §2.2): the run's write of each field compiled against the `B` it read. The
 * record merges when every field's compile reproduces the edits the record carries for it byte for
 * byte, and no field the record does not carry is written: its edits become canonical as authored.
 * Otherwise the run's writes stand (Head), each field's compile placed under the deployment's
 * writer. A run that writes nothing a field does not already hold authors nothing (`none`).
 */
export class Compile {
  static of(this: void, record: Record, writer: Writer, writes: readonly Written[]): Compiled {
    const carried = new Map<string, { readonly edits: readonly Edit[]; readonly clock: number }>();
    let clock = record.clock;
    for (const write of record.fields) {
      carried.set(new TextDecoder().decode(write.field), { edits: write.edits, clock });
      clock += writeMinted(write);
    }
    const compiled = writes.map((write) => {
      const held = carried.get(write.field);
      return { write, edits: Compile.edits(write, writer, held?.clock ?? clock) };
    });
    const authored = compiled.filter(({ edits }) => edits.length > 0);
    if (authored.length === 0) return { outcome: "none", queued: [] };
    const written = new Set(authored.map(({ write }) => write.field));
    const merged =
      [...carried.keys()].every((field) => written.has(field)) &&
      authored.every(({ write, edits }) => {
        const held = carried.get(write.field);
        return held !== undefined && Bytes.equal(editBytes(edits), editBytes(held.edits));
      });
    const queued = authored.map(({ write, edits }): Queued => {
      const text = write.base.text;
      const own = merged ? edits : Compile.edits(write, Remap.PLACEHOLDER, 0);
      return {
        field: write.field,
        base: write.base.base,
        clock: carried.get(write.field)?.clock ?? 0,
        changes: editBytes(own),
        removed: text === undefined ? "" : Diff.removed(text, TextRecord.parse(editBytes(own))),
        fixes: write.base.fixes,
        needs: write.base.needs,
      };
    });
    return { outcome: merged ? "merge" : "head", queued };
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
