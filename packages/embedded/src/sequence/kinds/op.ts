/**
 * What travels (protocol §3.1, §3.3), for every kind: a record's edits, each a change at a
 * container's path, positional against the state the edits before it left; and a canonical
 * entry's ops, positional at the canonical state before each, carrying the ids they expect. A
 * path names a nested container for its life: a map key, or a list item or tree node.
 * `crates/sequence/src/op.rs` writes the same bytes.
 */
import type { Scalar, Writer } from "../proto/id";
import { idKey } from "./state";
import { Bytes, Values, type Value } from "./value";

export type Step = { readonly key: string } | { readonly item: Scalar };
export type Path = readonly Step[];

/** `path := step*`, `step := 0x00 lp(key) | 0x01 item` (§2.1), behind the step count. */
export function writePath(out: Bytes, path: Path): void {
  out.len(path.length);
  for (const step of path) {
    if ("key" in step) {
      out.u8(0);
      out.str(step.key);
    } else {
      out.u8(1);
      out.id(step.item);
    }
  }
}

/**
 * The key every container and lane is held under: each step as text, never encoded, since a
 * lookup per item is the compile's hottest path.
 */
export function pathKey(path: Path): string {
  let out = "";
  for (const step of path) out += "key" in step ? `/k${step.key}` : `/i${idKey(step.item)}`;
  return out;
}

export function child(path: Path, step: Step): Path {
  return [...path, step];
}

/**
 * One change a record authors, against the state the changes before it left. Inserted scalars
 * and placed items mint the writer's clock from the record's `clock`, in order. A move, a
 * retraction and a mark name the ids they expect, as the device saw them.
 */
export type Change =
  | { readonly kind: "insert"; readonly rank: number; readonly text: string }
  | { readonly kind: "delete"; readonly rank: number; readonly len: number }
  | {
      readonly kind: "mark";
      readonly from: number;
      readonly to: number;
      readonly key: string;
      readonly value: Value | undefined;
      /** Exactly the scalars its author marked, as runs of consecutive ids. */
      readonly covers: readonly (readonly [Scalar, number])[];
    }
  | {
      readonly kind: "place";
      readonly parent: Scalar | undefined;
      readonly rank: number;
      readonly values: readonly Value[];
    }
  | {
      readonly kind: "retract";
      readonly parent: Scalar | undefined;
      readonly rank: number;
      readonly id: Scalar;
    }
  | {
      readonly kind: "move";
      readonly from: Scalar | undefined;
      readonly at: number;
      readonly to: Scalar | undefined;
      readonly rank: number;
      readonly id: Scalar;
    }
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  | { readonly kind: "count"; readonly delta: number }
  | { readonly kind: "cell"; readonly value: Value };

export interface Edit {
  readonly path: Path;
  readonly change: Change;
}

/** The scalars and items an edit mints. */
export function minted(edit: Edit): number {
  const change = edit.change;
  if (change.kind === "insert") return Array.from(change.text).length;
  if (change.kind === "place") return change.values.length;
  return 0;
}

function writeEdit(out: Bytes, edit: Edit): void {
  writePath(out, edit.path);
  const change = edit.change;
  switch (change.kind) {
    case "insert":
      out.u8(1);
      out.u32(change.rank);
      out.str(change.text);
      break;
    case "delete":
      out.u8(2);
      out.u32(change.rank);
      out.u32(change.len);
      break;
    case "mark":
      out.u8(3);
      out.u32(change.from);
      out.u32(change.to);
      out.str(change.key);
      out.optValue(change.value);
      out.len(change.covers.length);
      for (const [first, count] of change.covers) {
        out.id(first);
        out.u32(count);
      }
      break;
    case "place":
      out.u8(4);
      out.optId(change.parent);
      out.u32(change.rank);
      out.len(change.values.length);
      for (const value of change.values) Values.encode(value, out);
      break;
    case "retract":
      out.u8(5);
      out.optId(change.parent);
      out.u32(change.rank);
      out.id(change.id);
      break;
    case "move":
      out.u8(6);
      out.optId(change.from);
      out.u32(change.at);
      out.optId(change.to);
      out.u32(change.rank);
      out.id(change.id);
      break;
    case "assign":
      out.u8(7);
      out.str(change.key);
      Values.encode(change.value, out);
      break;
    case "unset":
      out.u8(8);
      out.str(change.key);
      break;
    case "add":
      out.u8(9);
      Values.encode(change.value, out);
      break;
    case "remove":
      out.u8(10);
      Values.encode(change.value, out);
      break;
    case "count":
      out.u8(11);
      out.f64(change.delta);
      break;
    case "cell":
      out.u8(12);
      Values.encode(change.value, out);
      break;
  }
}

/** The edits' bytes alone: what the deployment's compile must reproduce (model A). */
export function editBytes(edits: readonly Edit[]): Uint8Array {
  const out = new Bytes();
  writeEdits(out, edits);
  return out.finish();
}

function writeEdits(out: Bytes, edits: readonly Edit[]): void {
  out.len(edits.length);
  for (const edit of edits) writeEdit(out, edit);
}

/** A device's write of one field. */
export interface Record {
  readonly counter: number;
  readonly base: number;
  readonly clock: number;
  readonly edits: readonly Edit[];
}

export function recordMinted(record: Record): number {
  return record.edits.reduce((sum, edit) => sum + minted(edit), 0);
}

export function encodeRecord(record: Record): Uint8Array {
  const out = new Bytes();
  out.u64(record.counter);
  out.u64(record.base);
  out.u64(record.clock);
  writeEdits(out, record.edits);
  return out.finish();
}

/** One canonical op, checked against the ids it expects before it applies. */
export type Op =
  | {
      readonly kind: "insert";
      readonly rank: number;
      readonly left: Scalar | undefined;
      readonly first: Scalar;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly rank: number; readonly len: number; readonly first: Scalar }
  | {
      readonly kind: "mark";
      readonly rank: number;
      readonly len: number;
      readonly key: string;
      readonly value: Value | undefined;
      readonly first: Scalar;
      readonly last: Scalar;
    }
  | {
      readonly kind: "place";
      readonly parent: Scalar | undefined;
      readonly rank: number;
      readonly left: Scalar | undefined;
      readonly items: readonly (readonly [Scalar, Value | undefined])[];
    }
  | {
      readonly kind: "unplace";
      readonly parent: Scalar | undefined;
      readonly rank: number;
      readonly len: number;
      readonly first: Scalar;
      readonly retract: boolean;
    }
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  | { readonly kind: "count"; readonly value: number }
  | { readonly kind: "cell"; readonly value: Value };

/** An op at its container's path; a fixup is the sequencer's, a walker event of its own. */
export interface Canon {
  readonly path: Path;
  readonly op: Op;
  readonly fixup: boolean;
}

function writeCanon(out: Bytes, canon: Canon): void {
  writePath(out, canon.path);
  out.u8(canon.fixup ? 1 : 0);
  const op = canon.op;
  switch (op.kind) {
    case "insert":
      out.u8(1);
      out.u32(op.rank);
      out.optId(op.left);
      out.id(op.first);
      out.str(op.text);
      break;
    case "delete":
      out.u8(2);
      out.u32(op.rank);
      out.u32(op.len);
      out.id(op.first);
      break;
    case "mark":
      out.u8(3);
      out.u32(op.rank);
      out.u32(op.len);
      out.str(op.key);
      out.optValue(op.value);
      out.id(op.first);
      out.id(op.last);
      break;
    case "place":
      out.u8(4);
      out.optId(op.parent);
      out.u32(op.rank);
      out.optId(op.left);
      out.len(op.items.length);
      for (const [id, value] of op.items) {
        out.id(id);
        out.optValue(value);
      }
      break;
    case "unplace":
      out.u8(5);
      out.optId(op.parent);
      out.u32(op.rank);
      out.u32(op.len);
      out.id(op.first);
      out.u8(op.retract ? 1 : 0);
      break;
    case "assign":
      out.u8(7);
      out.str(op.key);
      Values.encode(op.value, out);
      break;
    case "unset":
      out.u8(8);
      out.str(op.key);
      break;
    case "add":
      out.u8(9);
      Values.encode(op.value, out);
      break;
    case "remove":
      out.u8(10);
      Values.encode(op.value, out);
      break;
    case "count":
      out.u8(11);
      out.f64(op.value);
      break;
    case "cell":
      out.u8(12);
      Values.encode(op.value, out);
      break;
  }
}

/** One canonical entry: its seq, the group it names, the visible root after it, and its ops. */
export interface Entry {
  readonly seq: number;
  readonly writer: Writer;
  readonly counter: number;
  readonly root: Uint8Array;
  readonly ops: readonly Canon[];
}

export function encodeEntry(entry: Entry): Uint8Array {
  const out = new Bytes();
  out.u64(entry.seq);
  out.raw(entry.writer.bytes);
  out.u64(entry.counter);
  out.raw(entry.root);
  out.len(entry.ops.length);
  for (const op of entry.ops) writeCanon(out, op);
  return out.finish();
}
