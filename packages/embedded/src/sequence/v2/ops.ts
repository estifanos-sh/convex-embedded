/**
 * The record and canonical forms of every kind (docs/laws/fields.md): an edit or op names its
 * container by its path (`step*`; the field's root is the empty path, so a text's bytes are a
 * container varint of 0, as before), then its kind's form. A record's edits are resolved
 * identities; an entry's ops are id form, with ranks gone from the wire. A drop
 * (`0x0F count (first u64(len))*`) takes id runs out of every view at its entry's seq
 * (docs/laws/retention.md). `crates/sequence/src/v2/ops.rs` is the same.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";
import { type Path, readPath, writePath } from "../op";
import { Codec } from "./codec";
import { ADD, ASSIGN, CELL, CLEAR, COUNT, Keyed, type KeyedEdit, REMOVE, UNSET } from "./keyed";
import { List, type ListEdit, type ListOp, MOVE, PLACE, RETRACT, UNPLACE } from "./list";
import { MARK, MarkEdit, MarkOp } from "./marks";
import { DELETE, INSERT, Text, type TextEdit, type TextOp } from "./text";

export type EditForm =
  | { readonly kind: "text"; readonly edit: TextEdit }
  | { readonly kind: "mark"; readonly edit: MarkEdit }
  | { readonly kind: "list"; readonly edit: ListEdit }
  | { readonly kind: "keyed"; readonly edit: KeyedEdit };

export type OpForm =
  | { readonly kind: "text"; readonly op: TextOp }
  | { readonly kind: "mark"; readonly op: MarkOp }
  | { readonly kind: "list"; readonly op: ListOp }
  | { readonly kind: "keyed"; readonly op: KeyedEdit }
  | { readonly kind: "drop"; readonly runs: readonly (readonly [Id, number])[] };

const DROP = 0x0f;
const KEYED = [ASSIGN, UNSET, ADD, REMOVE, COUNT, CELL, CLEAR];

export class Edit {
  constructor(
    readonly path: Path,
    readonly form: EditForm,
  ) {}

  write(out: Bytes): void {
    writePath(out, this.path);
    const form = this.form;
    switch (form.kind) {
      case "text":
        Text.writeEdit(form.edit, out);
        return;
      case "mark":
        form.edit.write(out);
        return;
      case "list":
        List.writeEdit(form.edit, out);
        return;
      case "keyed":
        Keyed.write(form.edit, out);
    }
  }

  static read(reader: Reader): Edit {
    const path = readPath(reader);
    const tag = reader.byte();
    if (tag === INSERT || tag === DELETE)
      return new Edit(path, { kind: "text", edit: Text.readEdit(tag, reader) });
    if (tag === MARK) return new Edit(path, { kind: "mark", edit: MarkEdit.read(reader) });
    if (tag === PLACE || tag === RETRACT || tag === MOVE)
      return new Edit(path, { kind: "list", edit: List.readEdit(tag, reader) });
    if (KEYED.includes(tag))
      return new Edit(path, { kind: "keyed", edit: Keyed.read(tag, reader) });
    return reader.refuse("an edit");
  }

  /** The ids it mints in the record's one walk (`mint.ts`). */
  get minted(): number {
    const form = this.form;
    if (form.kind === "text") return Text.minted(form.edit);
    if (form.kind === "list") return List.minted(form.edit);
    return 0;
  }
}

export class Op {
  constructor(
    readonly path: Path,
    readonly form: OpForm,
  ) {}

  write(out: Bytes): void {
    writePath(out, this.path);
    const form = this.form;
    switch (form.kind) {
      case "text":
        Text.writeOp(form.op, out);
        return;
      case "mark":
        form.op.write(out);
        return;
      case "list":
        List.writeOp(form.op, out);
        return;
      case "keyed":
        Keyed.write(form.op, out);
        return;
      case "drop":
        out.byte(DROP);
        out.count(form.runs.length);
        for (const [first, len] of form.runs) {
          Codec.id(out, first);
          out.count(len);
        }
    }
  }

  static read(reader: Reader): Op {
    const path = readPath(reader);
    const tag = reader.byte();
    if (tag === INSERT || tag === DELETE)
      return new Op(path, { kind: "text", op: Text.readOp(tag, reader) });
    if (tag === MARK) return new Op(path, { kind: "mark", op: MarkOp.read(reader) });
    if (tag === PLACE || tag === RETRACT || tag === UNPLACE)
      return new Op(path, { kind: "list", op: List.readOp(tag, reader) });
    if (KEYED.includes(tag)) return new Op(path, { kind: "keyed", op: Keyed.read(tag, reader) });
    if (tag === DROP) {
      const count = reader.count();
      const runs: (readonly [Id, number])[] = [];
      for (let at = 0; at < count; at++) {
        const first = Codec.readId(reader);
        runs.push([first, Codec.u32(reader, "a run length")]);
      }
      return new Op(path, { kind: "drop", runs });
    }
    return reader.refuse("an op");
  }

  encode(): Uint8Array {
    return Bytes.encode((out) => this.write(out));
  }

  static decode(bytes: Uint8Array): Op {
    const reader = new Reader(bytes);
    const op = Op.read(reader);
    reader.finish();
    return op;
  }
}
