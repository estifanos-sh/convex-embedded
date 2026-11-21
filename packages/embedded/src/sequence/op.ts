/**
 * The write law's edits, for every kind, in the one strict codec (`lib/writer.ts`,
 * `lib/reader.ts`): each a change at a container's path, positional against the state the edits
 * before it left. A path names a nested container for its life: a map key, or a list item or tree
 * node. `crates/sequence/src/op.rs` writes the same bytes.
 */
import type { Value } from "convex/values";

import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Id } from "./id";
import { Writers } from "./codec";

export type Step = { readonly key: string } | { readonly item: Id };
export type Path = readonly Step[];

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
      readonly covers: readonly (readonly [Id, number])[];
    }
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly rank: number;
      readonly values: readonly Value[];
    }
  | {
      readonly kind: "retract";
      readonly parent: Id | undefined;
      readonly rank: number;
      readonly id: Id;
    }
  | {
      readonly kind: "move";
      readonly from: Id | undefined;
      readonly at: number;
      readonly to: Id | undefined;
      readonly rank: number;
      readonly id: Id;
    }
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  /** A count's difference: the written value less the base, an integer. */
  | { readonly kind: "count"; readonly delta: number }
  | { readonly kind: "cell"; readonly value: Value }
  /** A nested cell's assignment retracted: its key renders absent again. */
  | { readonly kind: "clear" };

export interface Edit {
  readonly path: Path;
  readonly change: Change;
}

function writeValue(out: Bytes, value: Value | undefined): void {
  if (value === undefined) out.byte(0);
  else {
    out.byte(1);
    out.value(value);
  }
}

function readValue(reader: Reader): Value | undefined {
  return reader.bool() ? reader.value() : undefined;
}

/**
 * `path := step*`, `step := 0x00 lp(key) | 0x01 item`, behind the step count, its items among the
 * message's ids.
 */
export function writePath(out: Bytes, path: Path, ids: Writers): void {
  out.count(path.length);
  for (const step of path) {
    if ("key" in step) {
      out.byte(0);
      out.str(step.key);
    } else {
      out.byte(1);
      ids.id(out, step.item);
    }
  }
}

export function readPath(reader: Reader, ids: Writers): Path {
  const count = reader.count();
  const path: Step[] = [];
  for (let at = 0; at < count; at++)
    path.push(reader.tag(2) === 0 ? { key: reader.str() } : { item: ids.readId(reader) });
  return path;
}

export function child(path: Path, step: Step): Path {
  return [...path, step];
}

/** The scalars and items an edit mints. */
export function minted(edit: Edit): number {
  const change = edit.change;
  if (change.kind === "insert") return Array.from(change.text).length;
  if (change.kind === "place") return change.values.length;
  return 0;
}

function writeEdit(out: Bytes, edit: Edit, ids: Writers): void {
  writePath(out, edit.path, ids);
  const change = edit.change;
  switch (change.kind) {
    case "insert":
      out.byte(0);
      out.u32(change.rank);
      out.str(change.text);
      break;
    case "delete":
      out.byte(1);
      out.u32(change.rank);
      out.u32(change.len);
      break;
    case "mark":
      out.byte(2);
      out.u32(change.from);
      out.u32(change.to);
      out.str(change.key);
      writeValue(out, change.value);
      out.count(change.covers.length);
      for (const [first, count] of change.covers) {
        ids.id(out, first);
        out.u32(count);
      }
      break;
    case "place":
      out.byte(3);
      ids.optId(out, change.parent);
      out.u32(change.rank);
      out.count(change.values.length);
      for (const value of change.values) out.value(value);
      break;
    case "retract":
      out.byte(4);
      ids.optId(out, change.parent);
      out.u32(change.rank);
      ids.id(out, change.id);
      break;
    case "move":
      out.byte(5);
      ids.optId(out, change.from);
      out.u32(change.at);
      ids.optId(out, change.to);
      out.u32(change.rank);
      ids.id(out, change.id);
      break;
    case "assign":
      out.byte(6);
      out.str(change.key);
      out.value(change.value);
      break;
    case "unset":
      out.byte(7);
      out.str(change.key);
      break;
    case "add":
      out.byte(8);
      out.value(change.value);
      break;
    case "remove":
      out.byte(9);
      out.value(change.value);
      break;
    case "count":
      out.byte(10);
      out.i64(change.delta);
      break;
    case "cell":
      out.byte(11);
      out.value(change.value);
      break;
    case "clear":
      out.byte(12);
      break;
  }
}

function readChange(reader: Reader, ids: Writers): Change {
  switch (reader.tag(13)) {
    case 0:
      return { kind: "insert", rank: reader.u32(), text: reader.str() };
    case 1:
      return { kind: "delete", rank: reader.u32(), len: reader.u32() };
    case 2: {
      const from = reader.u32();
      const to = reader.u32();
      const key = reader.str();
      const value = readValue(reader);
      const count = reader.count();
      const covers: (readonly [Id, number])[] = [];
      for (let at = 0; at < count; at++) covers.push([ids.readId(reader), reader.u32()]);
      return { kind: "mark", from, to, key, value, covers };
    }
    case 3: {
      const parent = ids.readOptId(reader);
      const rank = reader.u32();
      const count = reader.count();
      const values: Value[] = [];
      for (let at = 0; at < count; at++) values.push(reader.value());
      return { kind: "place", parent, rank, values };
    }
    case 4:
      return {
        kind: "retract",
        parent: ids.readOptId(reader),
        rank: reader.u32(),
        id: ids.readId(reader),
      };
    case 5:
      return {
        kind: "move",
        from: ids.readOptId(reader),
        at: reader.u32(),
        to: ids.readOptId(reader),
        rank: reader.u32(),
        id: ids.readId(reader),
      };
    case 6:
      return { kind: "assign", key: reader.str(), value: reader.value() };
    case 7:
      return { kind: "unset", key: reader.str() };
    case 8:
      return { kind: "add", value: reader.value() };
    case 9:
      return { kind: "remove", value: reader.value() };
    case 10:
      return { kind: "count", delta: reader.i64() };
    case 11:
      return { kind: "cell", value: reader.value() };
    default:
      return { kind: "clear" };
  }
}

/** `count edit*`, one message's ids. */
function writeEdits(out: Bytes, edits: readonly Edit[]): void {
  const ids = new Writers();
  out.count(edits.length);
  for (const edit of edits) writeEdit(out, edit, ids);
}

function readEdits(reader: Reader): Edit[] {
  const ids = new Writers();
  const count = reader.count();
  const edits: Edit[] = [];
  for (let at = 0; at < count; at++) {
    const path = readPath(reader, ids);
    edits.push({ path, change: readChange(reader, ids) });
  }
  return edits;
}

/** The edits' bytes alone: what the deployment's compile must reproduce (model A). */
export function editBytes(edits: readonly Edit[]): Uint8Array {
  return Bytes.encode((out) => writeEdits(out, edits));
}

export function decodeEdits(bytes: Uint8Array): Edit[] {
  const reader = new Reader(bytes);
  const edits = readEdits(reader);
  reader.finish();
  return edits;
}
