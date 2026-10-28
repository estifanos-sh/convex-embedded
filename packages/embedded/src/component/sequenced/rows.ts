import { EmbeddedInvariantError } from "../../lib/error";
import { Writer } from "../../sequence/id";
import {
  decodeEntry,
  decodeResolved,
  encodeEntry,
  type Failure,
  resolvedBytes,
} from "../../sequence/op";
import { Edit, type Op } from "../../sequence/v2/ops";
import { Bytes } from "./bytes";
import type { Placing, Row } from "./fields";
import type { Drop } from "../../../../../docs/spec/fields/drops.yaml";

/**
 * A text record's edits as its log row keeps them: each insert's text held once, in the entry's
 * op that placed it (the op with its first id), so a row weighs its entry and its edits' ids, and
 * read back whole wherever the record form is replayed.
 */
export class Rows {
  /** `edits` encoded with every text insert's text left to the entry. */
  static strip(this: void, edits: readonly Edit[]): ArrayBuffer {
    return Bytes.buffer(
      resolvedBytes(
        edits.map((edit) => {
          const form = edit.form;
          if (form.kind !== "text" || form.edit.kind !== "insert") return edit;
          return new Edit(edit.path, { kind: "text", edit: { ...form.edit, text: "" } });
        }),
      ),
    );
  }

  /** Why a record whose placement alone crosses a Convex limit, or no log page can hold, is refused. */
  static readonly limited: Failure = { kind: "limitExceeded" };

  /**
   * `record` refused at `seq` for `failure`: a Head entry of its Head writer that writes nothing
   * and names the failure, so its writer's branch holds none of it and its device archives its
   * version under that code. A row whose failure's data the log page cannot hold (`fits`, Convex's
   * document size) is refused `limitExceeded` without it, so no data keeps a record queued.
   */
  static refused(
    this: void,
    record: Placing,
    seq: number,
    failure: Failure,
    fits: (row: Row) => boolean,
  ): Row {
    const row = Rows.#refused(record, seq, failure);
    return failure.kind === "limitExceeded" || fits(row)
      ? row
      : Rows.#refused(record, seq, Rows.limited);
  }

  static #refused(this: void, record: Placing, seq: number, failure: Failure): Row {
    const writer = new Writer(Bytes.of(record.writer));
    const author = Writer.head(writer, record.counter);
    const headOf = { writer, counter: record.counter };
    const entry = encodeEntry({
      seq,
      writer: author,
      counter: 0,
      headOf,
      refused: failure,
      root: undefined,
      resolved: [],
    });
    return {
      seq,
      base: record.base,
      writer: Bytes.buffer(author.bytes),
      counter: 0,
      head: { writer: Bytes.buffer(writer.bytes), counter: record.counter },
      changes: Bytes.buffer(resolvedBytes([])),
      pin: record.pin ?? record.base,
      entry: Bytes.buffer(entry),
    };
  }

  /**
   * The deployment's entry at `seq` of `ops`, the drops the floor allows
   * ({@link Drop}).
   */
  static dropped(this: void, seq: number, ops: readonly Op[]): Row {
    const writer = Writer.deployment();
    const entry = encodeEntry({
      seq,
      writer,
      counter: 0,
      headOf: undefined,
      refused: undefined,
      root: undefined,
      resolved: [...ops],
    });
    return {
      seq,
      base: seq - 1,
      writer: Bytes.buffer(writer.bytes),
      counter: 0,
      entry: Bytes.buffer(entry),
    };
  }

  /** `rows`, a batch's, its last entry carrying the field's root `root` after it. */
  static rooted(this: void, rows: readonly Row[], root: Uint8Array): Row[] {
    const last = rows.at(-1);
    if (last === undefined) return [];
    const entry = { ...decodeEntry(Bytes.of(last.entry)), root };
    return [...rows.slice(0, -1), { ...last, entry: Bytes.buffer(encodeEntry(entry)) }];
  }

  /** The record form of `row`'s edits, each insert's text read from its entry. */
  static changes(this: void, row: Row): Edit[] {
    if (row.changes === undefined) return [];
    const edits = decodeResolved(Bytes.of(row.changes));
    if (!edits.some((edit) => edit.form.kind === "text" && edit.form.edit.kind === "insert"))
      return edits;
    const texts = new Map<string, string>();
    for (const op of decodeEntry(Bytes.of(row.entry)).resolved)
      if (op.form.kind === "text" && op.form.op.kind === "insert")
        texts.set(op.form.op.first.key, op.form.op.text);
    return edits.map((edit) => {
      const form = edit.form;
      if (form.kind !== "text" || form.edit.kind !== "insert" || form.edit.text !== "") return edit;
      const text = texts.get(form.edit.first.key);
      if (text === undefined)
        throw new EmbeddedInvariantError("sequencer: a logged insert its entry did not place");
      return new Edit(edit.path, { kind: "text", edit: { ...form.edit, text } });
    });
  }
}
