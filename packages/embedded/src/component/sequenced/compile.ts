import { ConvexError, type Value } from "convex/values";

import { EmbeddedError, EmbeddedInadmissibleError, EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Diff } from "../../sequence/diff";
import { Writer } from "../../sequence/id";
import {
  type Change,
  type Edit,
  editBytes,
  positional,
  positionalEdits,
  resolvedBytes,
  type Record,
  recordCommands,
  writeMinted,
} from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Logged } from "../../sequence/logged";
import { FOLD } from "../../sequence/v2/integrate";
import { Mint } from "../../sequence/v2/mint";
import { Edit as Edit2 } from "../../sequence/v2/ops";
import type { QueryCtx } from "../server";
import type { Based } from "./answers";
import { Composite } from "./composite";
import { Frame } from "./frame";
import { Bytes } from "./bytes";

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
  /** A text's: its writer's pin when the record was authored (`Based.pin`). */
  readonly pin?: number | undefined;
  readonly needs: number;
}

/** A field's compiled edits as its row holds them, and how many commands they are. */
interface Bytes2 {
  readonly count: number;
  readonly changes: Uint8Array;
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
  static async of(
    this: void,
    db: QueryCtx["db"],
    record: Record,
    writer: Writer,
    writes: readonly Written[],
  ): Promise<Compiled> {
    Compile.#bound(recordCommands(record));
    const carried = new Map<
      string,
      {
        readonly edits: readonly Edit[];
        readonly text: Uint8Array | undefined;
        readonly clock: number;
        readonly base: number;
        readonly view: Uint8Array | undefined;
      }
    >();
    let clock = record.clock;
    for (const write of record.fields) {
      carried.set(new TextDecoder().decode(write.field), {
        edits: positionalEdits(write.edits),
        text: write.edits.kind === "resolved" ? resolvedBytes(write.edits.edits) : undefined,
        clock,
        base: write.base,
        view: write.edits.kind === "positional" ? write.edits.view : undefined,
      });
      clock += writeMinted(write);
    }
    const compile = async (write: Written, author: Writer, from: number): Promise<Bytes2> => {
      const text = write.base.text !== undefined;
      const edits = text
        ? await Compile.text(db, write, writer, new Mint(author, from))
        : await Compile.field(db, write, writer, new Mint(author, from));
      Compile.logged(text, edits);
      return Compile.#text(edits);
    };
    const compiled: { readonly write: Written; readonly bytes: Bytes2 }[] = [];
    for (const write of writes)
      compiled.push({
        write,
        bytes: await compile(write, writer, carried.get(write.field)?.clock ?? clock),
      });
    Compile.#bound(compiled.reduce((sum, { bytes }) => sum + bytes.count, 0));
    const authored = compiled.filter(({ bytes }) => bytes.count > 0);
    if (authored.length === 0) return { outcome: "none", queued: [] };
    const written = new Set(authored.map(({ write }) => write.field));
    // A positional edit of a kind other than text names a place in the view it was authored on:
    // equal bytes on a `B` that is not that view mean another place. A text's edits name ids,
    // which mean one place on every `B` (architecture v2 D4).
    const merged =
      [...carried.keys()].every((field) => written.has(field)) &&
      authored.every(({ write, bytes }) => {
        const held = carried.get(write.field);
        if (held === undefined || held.base !== write.base.base) return false;
        // A resolved record's edits name ids, which mean one place on every `B`, whatever its kind.
        if (held.text !== undefined) return Bytes.equal(bytes.changes, held.text);
        const root = write.base.root;
        return (
          (!held.edits.some(positional) ||
            (root !== undefined &&
              held.view !== undefined &&
              Bytes.equal(held.view, Bytes.of(root)))) &&
          Bytes.equal(bytes.changes, editBytes(held.edits))
        );
      });
    if (merged)
      return {
        outcome: "merge",
        queued: authored.map(({ write, bytes }) =>
          Compile.#queued(write, carried.get(write.field)?.clock ?? 0, bytes.changes),
        ),
      };
    const head = Writer.head(writer, record.counter);
    const queued: Queued[] = [];
    for (const { write, bytes } of compiled)
      if (bytes.count > 0 || carried.has(write.field))
        queued.push(
          Compile.#queued(
            write,
            0,
            bytes.count === 0 ? resolvedBytes([]) : (await compile(write, head, 0)).changes,
          ),
        );
    const run = new Set(writes.map((write) => write.field));
    for (const [field, held] of carried)
      if (!run.has(field))
        queued.push({
          field,
          base: held.base,
          clock: 0,
          changes: resolvedBytes([]),
          removed: "",
          needs: held.base,
        });
    return { outcome: "head", queued };
  }

  static #text(this: void, edits: readonly Edit2[]): Bytes2 {
    return { count: edits.length, changes: resolvedBytes(edits) };
  }

  /**
   * A text's write compiled against its `B` (architecture v2 §2.1, model A): the run's write diffed
   * against `B`'s text by the write law, its positions resolved to ids on `B`'s order (the token's
   * frame, descended into for the order pages the positions stand in) under the record's writer,
   * minting from `mint`: the record's clock for its own, its Head writer's from 0 for a Head. `B`
   * folds `folded` of the writer's records, which the record stands after.
   */
  static async text(
    this: void,
    db: QueryCtx["db"],
    write: Written,
    writer: Writer,
    mint: Mint,
  ): Promise<Edit2[]> {
    const { text, frame, folded, base, marks: rendered } = write.base;
    if (text === undefined || frame === undefined)
      throw new EmbeddedInvariantError("sequencer: a text's base with no frame");
    const changes = Compile.changes(write.field, text, rendered, write.written);
    if (changes.length === 0) return [];
    const descent = await Frame.decode(Bytes.of(frame)).open(
      db,
      write.field,
      writer,
      rendered !== undefined,
    );
    const placing = {
      writer,
      base,
      pin: write.base.pin ?? base,
      seq: FOLD + (folded ?? 0),
      own: true,
      names: false,
    };
    // `B`'s marks are the ones it renders, laid over its order: the stretches a mark resolves on.
    // A run cut by a load runs again on the text as it stood, the mint's walk with it.
    const start = mint.clock;
    return await descent.run((resolved) => {
      for (const mark of rendered ?? [])
        resolved.rich?.assign(resolved.order, mark.from, mark.to, mark.key, mark.value);
      const walk = new Mint(mint.writer, start);
      const edits = resolved.resolve(changes, placing, walk).map((form) => new Edit2([], form));
      mint.clock = walk.clock;
      return edits;
    });
  }

  /**
   * A write of a field of any kind but text compiled against its `B` (wave 3, model A): the run's
   * value diffed against `B`'s field by the write law, its positions resolved to ids on the field
   * the token's frame names under the record's writer, minting from `mint`. `B` folds `folded` of
   * the writer's records, which the record stands after.
   */
  static async field(
    this: void,
    db: QueryCtx["db"],
    write: Written,
    writer: Writer,
    mint: Mint,
  ): Promise<Edit2[]> {
    const { state, folded, base } = write.base;
    if (write.kind === undefined || state === undefined)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: `the base of ${write.field} holds no field`,
      });
    const field = await Composite.open(db, write.field, write.kind, Bytes.of(state));
    const placing = {
      writer,
      base,
      pin: write.base.pin ?? base,
      seq: FOLD + (folded ?? 0),
      own: true,
      names: false,
    };
    try {
      const changes = Diff.edits(field, write.written, mint.writer, mint.clock);
      return field.resolve(changes, placing, mint);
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

  /** The write law's changes: a plain text's hunk, or a rich text's hunk and then its marks. */
  static changes(
    this: void,
    field: string,
    text: string,
    rendered: Based["marks"],
    written: Value,
  ): Change[] {
    if (rendered === undefined) {
      if (typeof written !== "string")
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: `a text field ${field} was written a value that is not a string`,
        });
      return Diff.textChanges(text, written);
    }
    try {
      return Diff.richChanges({ text, marks: rendered }, written);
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

  /** Refuses a write whose log row could pass a document, as the device refuses it (`Logged`). */
  static logged(this: void, text: boolean, edits: readonly Edit2[]): void {
    try {
      Logged.check(text, edits);
    } catch (error) {
      if (!(error instanceof EmbeddedInadmissibleError)) throw error;
      throw new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: error.message,
      });
    }
  }

  static #bound(this: void, commands: number): void {
    if (commands > LIMITS.recordCommands)
      throw new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: `a record holds more than ${LIMITS.recordCommands} commands`,
      });
  }

  static #queued(this: void, write: Written, clock: number, changes: Uint8Array): Queued {
    return {
      field: write.field,
      base: write.base.base,
      clock,
      changes,
      removed: "",
      fixes: write.base.fixes,
      pin: write.base.pin,
      needs: write.base.needs,
    };
  }
}
