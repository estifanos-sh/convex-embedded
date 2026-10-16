import { EmbeddedInvariantError } from "../../lib/error";
import { decodeEntry, decodeResolved, encodeEntry, resolvedBytes } from "../../sequence/op";
import { Edit } from "../../sequence/v2/ops";
import { Bytes } from "./bytes";
import type { Row } from "./fields";

/**
 * A text record's edits as its log row keeps them: each insert's text held once, in the entry's
 * op that placed it (the op with its first id), so a row weighs its entry and its edits' ids, and
 * read back whole wherever the record form is replayed.
 */
export class Rows {
  /** `changes` with every text insert's text left to the entry. */
  static strip(this: void, changes: ArrayBuffer): ArrayBuffer {
    return Bytes.buffer(
      resolvedBytes(
        decodeResolved(Bytes.of(changes)).map((edit) => {
          const form = edit.form;
          if (form.kind !== "text" || form.edit.kind !== "insert") return edit;
          return new Edit(edit.path, { kind: "text", edit: { ...form.edit, text: "" } });
        }),
      ),
    );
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
