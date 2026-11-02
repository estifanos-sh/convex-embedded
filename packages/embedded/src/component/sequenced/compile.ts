import { ConvexError, type Value } from "convex/values";

import { EmbeddedError, EmbeddedInadmissibleError, EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { record } from "../../lib/record";
import { Diff } from "../../sequence/diff";
import { Writer } from "../../sequence/id";
import {
  type Change,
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
import type { Unsealed } from "./base";
import { Composite } from "./composite";
import type { Page } from "../../sequence/v2/store";
import { Frame } from "./frame";
import { Kept } from "./kept";
import { Bytes } from "./bytes";
import { type Name, Named } from "./named";
import { type Window, Windowed } from "./windowed";
import { Unhosted, type Unnamed } from "./unhosted";
import type { Rich } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Merged, Rooted } from "../../../../../docs/spec/fields/merge.yaml";

/** The run's write of one field, and the `B` it read there. */
export interface Written {
  readonly field: string;
  /** The field's kind; a text when absent. */
  readonly kind?: Kind | undefined;
  readonly base: Unsealed;
  readonly written: Value;
  readonly windows?: readonly Window[] | undefined;
  readonly unnamed?: readonly Unnamed[] | undefined;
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
  /** A text's: the ids its edits name, which no drop takes while it is queued (`Named`). */
  readonly named?: Name[] | undefined;
}

/** A field's compiled edits, as its row holds them, and how many commands they are. */
interface Bytes2 {
  readonly count: number;
  readonly changes: Uint8Array;
  readonly edits: readonly Edit2[];
}

/** A field's compile under one mint, and the same compile again under another over the same pages. */
interface Resolved {
  readonly edits: Edit2[];
  readonly again: (mint: Mint) => Promise<Edit2[]>;
}

/** How a record's run decided it, and the writes the sequencer is to place. */
export interface Compiled {
  readonly outcome: "merge" | "head" | "none";
  readonly queued: readonly Queued[];
}

/**
 * Model A ({@link Merged}): the run's write of each field compiled against the
 * `B` it read. The record merges when every field's compile reproduces the id-form edits the record
 * carries for it byte for byte, on the `B` it was authored on, and no field the record does not
 * carry is written: its edits become canonical as authored. Otherwise the run's writes stand
 * (Head): each field's compile, minted under the record's Head writer from clock 0 (`Writer.head`),
 * so its ids are fixed before the sequencer places it, and every field the record carries has a
 * Head entry, an empty one where the run left it as `B` held it, which its device waits for. A run
 * that writes nothing a field does not already hold authors nothing (`none`). A record holds at
 * most `recordCommands` commands across its fields: one that carries more, or whose run compiles
 * more, is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, which the push settles the record as.
 * See {@link Rooted}.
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
        readonly text: Uint8Array | undefined;
        readonly clock: number;
        readonly base: number;
      }
    >();
    let clock = record.clock;
    for (const write of record.fields) {
      carried.set(new TextDecoder().decode(write.field), {
        text: write.edits.kind === "resolved" ? resolvedBytes(write.edits.edits) : undefined,
        clock,
        base: write.base,
      });
      clock += writeMinted(write);
    }
    const compile = async (write: Written, from: number) => {
      const text = write.base.text !== undefined;
      const { edits, again } = text
        ? await Compile.text(db, write, writer, new Mint(writer, from))
        : await Compile.field(db, write, writer, new Mint(writer, from));
      const bytes = Compile.#text(edits);
      Compile.logged(text, edits, bytes.changes);
      return {
        bytes,
        head: async (author: Writer): Promise<Bytes2> => {
          const out = Compile.#text(await again(new Mint(author, 0)));
          Compile.logged(text, out.edits, out.changes);
          return out;
        },
      };
    };
    const compiled: {
      readonly write: Written;
      readonly bytes: Bytes2;
      readonly head: (author: Writer) => Promise<Bytes2>;
    }[] = [];
    for (const write of writes)
      compiled.push({
        write,
        ...(await compile(write, carried.get(write.field)?.clock ?? clock)),
      });
    Compile.#bound(compiled.reduce((sum, { bytes }) => sum + bytes.count, 0));
    const authored = compiled.filter(({ bytes }) => bytes.count > 0);
    if (authored.length === 0) return { outcome: "none", queued: [] };
    const written = new Set(authored.map(({ write }) => write.field));
    // A record's edits name ids, which mean one place on every `B`, whatever its kind
    //: equal bytes merge.
    const merged =
      [...carried.keys()].every((field) => written.has(field)) &&
      authored.every(({ write, bytes }) => {
        const held = carried.get(write.field);
        return (
          held !== undefined &&
          held.base === write.base.base &&
          held.text !== undefined &&
          Bytes.equal(bytes.changes, held.text)
        );
      });
    if (merged)
      return {
        outcome: "merge",
        queued: authored.map(({ write, bytes }) =>
          Compile.#queued(write, carried.get(write.field)?.clock ?? 0, bytes),
        ),
      };
    const head = Writer.head(writer, record.counter);
    const queued: Queued[] = [];
    for (const { write, bytes, head: again } of compiled)
      if (bytes.count > 0 || carried.has(write.field))
        queued.push(
          Compile.#queued(write, 0, bytes.count === 0 ? Compile.#text([]) : await again(head)),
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
    return { count: edits.length, changes: resolvedBytes(edits), edits };
  }

  /**
   * A text's write compiled against its `B` ({@link Merged}): the run's write diffed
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
  ): Promise<Resolved> {
    const { text, frame, folded, base, marks: rendered } = write.base;
    if (text === undefined || frame === undefined)
      throw new EmbeddedInvariantError("sequencer: a text's base with no frame");
    const changes = Compile.changes(write.field, text, rendered, write.written);
    if (changes.length === 0) return { edits: [], again: async () => [] };
    const descent = await Frame.decode(Bytes.of(frame)).open(
      db,
      write.field,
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
    await descent.reach(rendered ?? [], (resolved, mark) => {
      resolved.order.seekVisible(mark.from);
      resolved.order.seekVisible(mark.to - 1);
    });
    // `B`'s marks are the ones it renders, laid over its order: the stretches a mark resolves on.
    if (rendered !== undefined && rendered.length > 0)
      await descent.run((resolved) => {
        for (const mark of rendered)
          resolved.rich?.assign(resolved.order, mark.from, mark.to, mark.key, mark.value, 0);
      });
    // A run cut by a load runs again on the text as it stood, the mint's walk with it.
    const resolve = async (to: Mint): Promise<Edit2[]> => {
      const start = to.clock;
      return await descent.trial((resolved) => {
        const walk = new Mint(to.writer, start);
        const edits = resolved.resolve(changes, placing, walk).map((form) => new Edit2([], form));
        to.clock = walk.clock;
        return edits;
      });
    };
    return { edits: await resolve(mint), again: resolve };
  }

  /**
   * A write of a field of any kind but text compiled against its `B` (model A): the run's
   * value diffed against `B`'s field by the write law, its positions resolved to ids on the field
   * the token's frame names under the record's writer, minting from `mint`. `B` folds `folded` of
   * the writer's records, which the record stands after. Beside the edits, the pages the frame
   * carried, by key. `shown`, the value a hosted `B` renders as its read handed it over, tells which
   * kept items the write leaves as they render (`Kept`).
   */
  static async field(
    this: void,
    db: QueryCtx["db"],
    write: Written,
    writer: Writer,
    mint: Mint,
    shown?: Value,
  ): Promise<Resolved & { readonly pages: ReadonlyMap<string, Page> }> {
    const { state, folded, base } = write.base;
    if (write.kind === undefined || state === undefined)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: `the base of ${write.field} holds no field`,
      });
    const windows = write.windows ?? [];
    const { reach, pages } = await Composite.open(
      db,
      write.field,
      write.kind,
      Bytes.of(state),
      windows.length === 0,
    );
    const windowed = windows.length === 0 ? undefined : await Windowed.read(reach, windows);
    const written =
      write.unnamed === undefined
        ? write.written
        : await Unhosted.of(db, reach, write.kind, windowed, write.written, write.unnamed);
    const placing = {
      writer,
      base,
      pin: write.base.pin ?? base,
      seq: FOLD + (folded ?? 0),
      own: true,
      names: false,
    };
    const resolve = async (to: Mint): Promise<Edit2[]> => {
      try {
        const changes = await reach.read((field) =>
          windowed === undefined
            ? Diff.edits(
                shown === undefined ? field : new Kept(field, shown),
                written,
                to.writer,
                to.clock,
              )
            : windowed.ranked(Diff.edits(windowed.on(field), written, to.writer, to.clock)),
        );
        // A run cut by a load runs again on the field as it stood, the mint's walk with it.
        const start = to.clock;
        return await reach.trial((field) => {
          const walk = new Mint(to.writer, start);
          const out = field.resolve(changes, placing, walk);
          to.clock = walk.clock;
          return out;
        });
      } catch (error) {
        if (error instanceof EmbeddedError)
          throw new ConvexError({
            code: error.code,
            message: error.message,
            ...(error.refusal === undefined ? {} : { refusal: error.refusal }),
          });
        throw error;
      }
    };
    const edits = await resolve(mint);
    return { edits, again: resolve, pages: new Map([...pages, ...reach.store.loaded()]) };
  }

  /**
   * Refuses the rich text an insert starts with any marks, as the device refuses it
   * ({@link Rich}): a mark lands in a later mutation.
   */
  static seed(
    this: void,
    kind: Kind | undefined,
    place: { readonly table: string; readonly field: string },
    written: Value,
  ): void {
    if (kind?.kind !== "rich") return;
    const marks = record(written)?.["marks"];
    if (Array.isArray(marks) && marks.length === 0) return;
    throw new ConvexError({
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: `insert: ${place.table}.${place.field} initial rich text carries no marks; mark it in a later mutation`,
    });
  }

  /** The write law's changes: a plain text's hunk, or a rich text's hunk and then its marks. */
  static changes(
    this: void,
    field: string,
    text: string,
    rendered: Based["marks"],
    written: Value,
  ): Change[] {
    try {
      if (rendered === undefined) {
        if (typeof written !== "string")
          throw new ConvexError({
            code: "EMBEDDED_INVALID_ARGUMENT",
            message: `a text field ${field} was written a value that is not a string`,
          });
        return Diff.textChanges(text, written);
      }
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
  static logged(this: void, text: boolean, edits: readonly Edit2[], changes: Uint8Array): void {
    try {
      Logged.check(text, edits, changes);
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

  static #queued(this: void, write: Written, clock: number, compiled: Bytes2): Queued {
    return {
      field: write.field,
      base: write.base.base,
      clock,
      changes: compiled.changes,
      ...(write.base.text === undefined ? {} : { named: Named.of(compiled.edits) }),
      removed: "",
      fixes: write.base.fixes,
      pin: write.base.pin,
      needs: write.base.needs,
    };
  }
}
