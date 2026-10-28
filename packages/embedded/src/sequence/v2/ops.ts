/**
 * The record and canonical forms of every kind ({@link Resolved}): an edit or op names its
 * container by its path (`step*`; the field's root is the empty path, so a text's bytes are a
 * container varint of 0, as before), then its kind's form. A record's edits are resolved
 * identities; an entry's ops are id form, with ranks gone from the wire. A drop
 * (`0x0F count (first u64(len))*`) takes id runs out of every view at its entry's seq
 * ({@link Drop}). Every id is spelled among its message's (`Writers`).
 * `crates/sequence/src/v2/ops.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";
import { type Path, readPath, writePath } from "../op";
import { Codec, Writers } from "./codec";
import type { Interval, Range } from "./resolve";
import type { Drop } from "../../../../../docs/spec/fields/drops.yaml";
import type { Resolved } from "../../../../../docs/spec/fields/merge.yaml";

export const INSERT = 0x01;
export const DELETE = 0x02;

/** A text edit as a record carries it. */
export type TextEdit =
  | {
      readonly kind: "insert";
      readonly left: Id | undefined;
      readonly first: Id;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly range: Range };

/** A text op as a canonical entry carries it. */
export type TextOp =
  | {
      readonly kind: "insert";
      readonly left: Id | undefined;
      readonly first: Id;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly interval: Interval };

export const MARK = 0x03;

/** `0x03 range lp(key) opt(value)`: the scalars its author marked. */
export class MarkEdit {
  constructor(
    readonly range: Range,
    readonly key: string,
    readonly value: Value | undefined,
  ) {}

  write(out: Bytes, ids: Writers): void {
    out.byte(MARK);
    ids.range(out, this.range);
    out.str(this.key);
    Codec.optValue(out, this.value);
  }

  static read(reader: Reader, ids: Writers): MarkEdit {
    const range = ids.readRange(reader);
    const key = reader.str();
    return new MarkEdit(range, key, Codec.readOptValue(reader));
  }
}

/** `0x03 interval lp(key) opt(value)`: one head interval of a mark. */
export class MarkOp {
  constructor(
    readonly interval: Interval,
    readonly key: string,
    readonly value: Value | undefined,
  ) {}

  write(out: Bytes, ids: Writers): void {
    out.byte(MARK);
    ids.interval(out, this.interval);
    out.str(this.key);
    Codec.optValue(out, this.value);
  }

  static read(reader: Reader, ids: Writers): MarkOp {
    const interval = ids.readInterval(reader);
    const key = reader.str();
    return new MarkOp(interval, key, Codec.readOptValue(reader));
  }
}

export const PLACE = 0x04;
export const RETRACT = 0x05;
export const UNPLACE = 0x06;
export const MOVE = 0x07;

/** A list or tree edit as a record carries it. */
export type ListEdit =
  /** `0x04 opt(parent) opt(leftKey) count value*`: items minted in order. */
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly values: readonly Value[];
    }
  /** `0x05 range`: the placements rendering between its ends. */
  | { readonly kind: "retract"; readonly range: Range }
  /**
   * `0x07 item leaves opt(parent) opt(leftKey) opt(value)`: its new placement's key is minted,
   * never written; a plain item carries its value.
   */
  | {
      readonly kind: "move";
      readonly item: Id;
      readonly leaves: Id;
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly value: Value | undefined;
    };

/**
 * What a placement places: a fresh item and its value (a plain value, or a map item's plain
 * fields), or an existing item, which a move or the cycle law places again, and a plain one's
 * value.
 */
export type Content =
  | { readonly kind: "value"; readonly value: Value }
  | { readonly kind: "item"; readonly item: Id; readonly value: Value | undefined };

/** A list or tree op as a canonical entry carries it. */
export type ListOp =
  /**
   * `0x04 opt(parent) opt(left) count (key (0x00 value | 0x01 item opt(value)))*`: right after
   * `left`, each placement keyed by its own key.
   */
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly items: readonly (readonly [Id, Content])[];
    }
  /** `0x05 interval`: one head interval of a retraction. */
  | { readonly kind: "retract"; readonly interval: Interval }
  /** `0x06 target flags`: a placement taken out. */
  | {
      readonly kind: "unplace";
      readonly target: Id;
      readonly retract: boolean;
      readonly fixup: boolean;
    };

export const ASSIGN = 0x08;
export const UNSET = 0x09;
export const ADD = 0x0a;
export const REMOVE = 0x0b;
export const COUNT = 0x0c;
export const CELL = 0x0d;
export const CLEAR = 0x0e;

export type KeyedEdit =
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  /** A count's difference in a record; the count it reaches at the head in an op. */
  | { readonly kind: "count"; readonly value: number }
  | { readonly kind: "cell"; readonly value: Value }
  | { readonly kind: "clear" };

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

  /** The edit, its path's and form's ids among the message's (`ids`). */
  write(out: Bytes, ids: Writers): void {
    writePath(out, this.path, ids);
    const form = this.form;
    switch (form.kind) {
      case "text":
        writeTextEdit(form.edit, out, ids);
        return;
      case "mark":
        form.edit.write(out, ids);
        return;
      case "list":
        writeListEdit(form.edit, out, ids);
        return;
      case "keyed":
        writeKeyed(form.edit, out);
    }
  }

  static read(reader: Reader, ids: Writers): Edit {
    const path = readPath(reader, ids);
    const tag = reader.byte();
    if (tag === INSERT || tag === DELETE)
      return new Edit(path, { kind: "text", edit: readTextEdit(tag, reader, ids) });
    if (tag === MARK) return new Edit(path, { kind: "mark", edit: MarkEdit.read(reader, ids) });
    if (tag === PLACE || tag === RETRACT || tag === MOVE)
      return new Edit(path, { kind: "list", edit: readListEdit(tag, reader, ids) });
    if (KEYED.includes(tag)) return new Edit(path, { kind: "keyed", edit: readKeyed(tag, reader) });
    return reader.refuse("an edit");
  }

  /** The ids it mints in the record's one walk (`mint.ts`). */
  get minted(): number {
    const form = this.form;
    if (form.kind === "text") return textMinted(form.edit);
    if (form.kind === "list") return listMinted(form.edit);
    return 0;
  }
}

export class Op {
  constructor(
    readonly path: Path,
    readonly form: OpForm,
  ) {}

  /** The op, its path's and form's ids among the message's (`ids`). */
  write(out: Bytes, ids: Writers): void {
    writePath(out, this.path, ids);
    const form = this.form;
    switch (form.kind) {
      case "text":
        writeTextOp(form.op, out, ids);
        return;
      case "mark":
        form.op.write(out, ids);
        return;
      case "list":
        writeListOp(form.op, out, ids);
        return;
      case "keyed":
        writeKeyed(form.op, out);
        return;
      case "drop":
        out.byte(DROP);
        out.count(form.runs.length);
        for (const [first, len] of form.runs) {
          ids.id(out, first);
          out.count(len);
        }
    }
  }

  static read(reader: Reader, ids: Writers): Op {
    const path = readPath(reader, ids);
    const tag = reader.byte();
    if (tag === INSERT || tag === DELETE)
      return new Op(path, { kind: "text", op: readTextOp(tag, reader, ids) });
    if (tag === MARK) return new Op(path, { kind: "mark", op: MarkOp.read(reader, ids) });
    if (tag === PLACE || tag === RETRACT || tag === UNPLACE)
      return new Op(path, { kind: "list", op: readListOp(tag, reader, ids) });
    if (KEYED.includes(tag)) return new Op(path, { kind: "keyed", op: readKeyed(tag, reader) });
    if (tag === DROP) {
      const count = reader.count();
      const runs: (readonly [Id, number])[] = [];
      for (let at = 0; at < count; at++) {
        const first = ids.readId(reader);
        runs.push([first, Codec.u32(reader, "a run length")]);
      }
      return new Op(path, { kind: "drop", runs });
    }
    return reader.refuse("an op");
  }

  /** The op alone, a message of its own. */
  encode(): Uint8Array {
    return Bytes.encode((out) => this.write(out, new Writers()));
  }

  static decode(bytes: Uint8Array): Op {
    const reader = new Reader(bytes);
    const op = Op.read(reader, new Writers());
    reader.finish();
    return op;
  }
}

/** Scalars in code points: a text's length as its ids count it. */
export function scalars(text: string): number {
  let count = 0;
  for (let at = 0; at < text.length; at++) {
    const code = text.charCodeAt(at);
    if (code >= 0xd800 && code <= 0xdbff && at + 1 < text.length) at += 1;
    count += 1;
  }
  return count;
}

/** `0x01 opt(left) first lp(utf8)` or `0x02 range`. */
function writeTextEdit(edit: TextEdit, out: Bytes, ids: Writers): void {
  if (edit.kind === "insert") {
    out.byte(INSERT);
    ids.optId(out, edit.left);
    ids.id(out, edit.first);
    out.str(edit.text);
  } else {
    out.byte(DELETE);
    ids.range(out, edit.range);
  }
}

function readTextEdit(tag: number, reader: Reader, ids: Writers): TextEdit {
  if (tag === INSERT) {
    const left = ids.readOptId(reader);
    const first = ids.readId(reader);
    return { kind: "insert", left, first, text: reader.str() };
  }
  return { kind: "delete", range: ids.readRange(reader) };
}

/** The scalars it mints. */
function textMinted(edit: TextEdit): number {
  return edit.kind === "insert" ? scalars(edit.text) : 0;
}

/** `0x01 opt(left) first lp(utf8)` or `0x02 interval`. */
function writeTextOp(op: TextOp, out: Bytes, ids: Writers): void {
  if (op.kind === "insert") {
    out.byte(INSERT);
    ids.optId(out, op.left);
    ids.id(out, op.first);
    out.str(op.text);
  } else {
    out.byte(DELETE);
    ids.interval(out, op.interval);
  }
}

function readTextOp(tag: number, reader: Reader, ids: Writers): TextOp {
  if (tag === INSERT) {
    const left = ids.readOptId(reader);
    const first = ids.readId(reader);
    return { kind: "insert", left, first, text: reader.str() };
  }
  return { kind: "delete", interval: ids.readInterval(reader) };
}

function writeListEdit(edit: ListEdit, out: Bytes, ids: Writers): void {
  switch (edit.kind) {
    case "place":
      out.byte(PLACE);
      ids.optId(out, edit.parent);
      ids.optId(out, edit.left);
      out.count(edit.values.length);
      for (const value of edit.values) out.value(value);
      return;
    case "retract":
      out.byte(RETRACT);
      ids.range(out, edit.range);
      return;
    case "move":
      out.byte(MOVE);
      ids.id(out, edit.item);
      ids.id(out, edit.leaves);
      ids.optId(out, edit.parent);
      ids.optId(out, edit.left);
      Codec.optValue(out, edit.value);
  }
}

function readListEdit(tag: number, reader: Reader, ids: Writers): ListEdit {
  switch (tag) {
    case PLACE: {
      const parent = ids.readOptId(reader);
      const left = ids.readOptId(reader);
      const count = reader.count();
      const values: Value[] = [];
      for (let at = 0; at < count; at++) values.push(reader.value());
      return { kind: "place", parent, left, values };
    }
    case RETRACT:
      return { kind: "retract", range: ids.readRange(reader) };
    default: {
      const item = ids.readId(reader);
      const leaves = ids.readId(reader);
      const parent = ids.readOptId(reader);
      const left = ids.readOptId(reader);
      return { kind: "move", item, leaves, parent, left, value: Codec.readOptValue(reader) };
    }
  }
}

/** The ids it mints: a placed item each, and a move's new placement. */
function listMinted(edit: ListEdit): number {
  switch (edit.kind) {
    case "place":
      return edit.values.length;
    case "move":
      return 1;
    case "retract":
      return 0;
  }
}

function writeListOp(op: ListOp, out: Bytes, ids: Writers): void {
  switch (op.kind) {
    case "place":
      out.byte(PLACE);
      ids.optId(out, op.parent);
      ids.optId(out, op.left);
      out.count(op.items.length);
      for (const [key, content] of op.items) {
        ids.id(out, key);
        if (content.kind === "value") {
          out.byte(0);
          out.value(content.value);
        } else {
          out.byte(1);
          ids.id(out, content.item);
          Codec.optValue(out, content.value);
        }
      }
      return;
    case "retract":
      out.byte(RETRACT);
      ids.interval(out, op.interval);
      return;
    case "unplace":
      out.byte(UNPLACE);
      ids.id(out, op.target);
      out.byte((op.retract ? 1 : 0) | (op.fixup ? 2 : 0));
  }
}

function readListOp(tag: number, reader: Reader, ids: Writers): ListOp {
  switch (tag) {
    case PLACE: {
      const parent = ids.readOptId(reader);
      const left = ids.readOptId(reader);
      const count = reader.count();
      const items: (readonly [Id, Content])[] = [];
      for (let at = 0; at < count; at++) {
        const key = ids.readId(reader);
        const content: Content =
          reader.tag(2) === 0
            ? { kind: "value", value: reader.value() }
            : { kind: "item", item: ids.readId(reader), value: Codec.readOptValue(reader) };
        items.push([key, content]);
      }
      return { kind: "place", parent, left, items };
    }
    case RETRACT:
      return { kind: "retract", interval: ids.readInterval(reader) };
    default: {
      const target = ids.readId(reader);
      const flags = reader.byte();
      if (flags > 3) reader.refuse("unplace flags");
      return { kind: "unplace", target, retract: (flags & 1) === 1, fixup: (flags & 2) === 2 };
    }
  }
}

function writeKeyed(edit: KeyedEdit, out: Bytes): void {
  switch (edit.kind) {
    case "assign":
      out.byte(ASSIGN);
      out.str(edit.key);
      out.value(edit.value);
      return;
    case "unset":
      out.byte(UNSET);
      out.str(edit.key);
      return;
    case "add":
      out.byte(ADD);
      out.value(edit.value);
      return;
    case "remove":
      out.byte(REMOVE);
      out.value(edit.value);
      return;
    case "count":
      out.byte(COUNT);
      out.value(edit.value);
      return;
    case "cell":
      out.byte(CELL);
      out.value(edit.value);
      return;
    case "clear":
      out.byte(CLEAR);
  }
}

function readKeyed(tag: number, reader: Reader): KeyedEdit {
  switch (tag) {
    case ASSIGN: {
      const key = reader.str();
      return { kind: "assign", key, value: reader.value() };
    }
    case UNSET:
      return { kind: "unset", key: reader.str() };
    case ADD:
      return { kind: "add", value: reader.value() };
    case REMOVE:
      return { kind: "remove", value: reader.value() };
    case COUNT: {
      const value = reader.value();
      return typeof value === "number" ? { kind: "count", value } : reader.refuse("a count");
    }
    case CELL:
      return { kind: "cell", value: reader.value() };
    default:
      return { kind: "clear" };
  }
}
