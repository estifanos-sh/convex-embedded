/**
 * What travels (protocol §3.1, §3.3), for every kind, in the one strict codec (`lib/writer.ts`,
 * `lib/reader.ts`): a record's edits, each a change at a container's path, positional against the
 * state the edits before it left; a canonical entry's ops, positional at the canonical state
 * before each and carrying the ids they expect; and the push's answer. A path names a nested
 * container for its life: a map key, or a list item or tree node. `crates/sequence/src/op.rs`
 * writes the same bytes.
 */
import type { Value } from "convex/values";

import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import { ID, Id, WRITER, Writer } from "./id";
import { Edit as Resolved, Op as Canonical } from "./v2/ops";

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

/**
 * One field a record writes: the field, the canonical seq `S` its edits stand on, and its edits.
 * `cap` (the page answer's capability, §2.3) and `sig` (an author's signature) are reserved:
 * neither changes what the record means, so neither enters its claim.
 */
export interface Write {
  readonly field: Uint8Array;
  readonly base: number;
  readonly cap?: Uint8Array | undefined;
  readonly edits: Edits;
  readonly sig?: Uint8Array | undefined;
}

/**
 * A field's edits, `0x00 count v2edit*` or `0x01 view[32] count edit*`. A text's are resolved
 * identities (architecture v2 §4.1, §7), standing on `base` and the writer's in-flight records,
 * with no view: equal ids on another `B` are the same write (D4). Every other kind's are
 * positional until wave 3 moves it, with the root of the view its device authored them on
 * (canonical(S) and its pending records, §4.4), so a positional edit merges only where the
 * deployment's `B` has that root.
 */
export type Edits =
  | { readonly kind: "resolved"; readonly edits: readonly Resolved[] }
  | { readonly kind: "positional"; readonly view: Uint8Array; readonly edits: readonly Edit[] };

/**
 * A device's record: the replica's one counter, the first clock its inserts mint (in field order,
 * then edit order), the oldest of the replica's records it held unresolved when it was authored
 * (`since`, the record's own counter when none), and the fields it writes. The writer's records
 * from `since` up to it are the ones its `B` may fold: a resend can follow a record that resolved
 * and left the device's pending set meanwhile, which `pending` no longer names.
 */
export interface Record {
  readonly counter: number;
  readonly clock: number;
  readonly since: number;
  readonly fields: readonly Write[];
}

/** One canonical op, checked against the ids it expects before it applies. */
export type Op =
  | {
      readonly kind: "insert";
      readonly rank: number;
      readonly left: Id | undefined;
      readonly first: Id;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly rank: number; readonly len: number; readonly first: Id }
  /** Marks the visible run `[rank, rank + len)`. */
  | {
      readonly kind: "mark";
      readonly rank: number;
      readonly len: number;
      readonly key: string;
      readonly value: Value | undefined;
      readonly first: Id;
      readonly last: Id;
    }
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly rank: number;
      readonly left: Id | undefined;
      readonly items: readonly (readonly [Id, Value | undefined])[];
    }
  | {
      readonly kind: "unplace";
      readonly parent: Id | undefined;
      readonly rank: number;
      readonly len: number;
      readonly first: Id;
      readonly retract: boolean;
    }
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  | { readonly kind: "count"; readonly value: number }
  | { readonly kind: "cell"; readonly value: Value }
  | { readonly kind: "clear" };

/**
 * An op at its container's path. A fixup is the sequencer's: a superseded placement, a placement
 * of a retracted item, or a tree move the cycle law reverts; it is a walker event of its own,
 * never part of the authored transform.
 */
export interface Canon {
  readonly path: Path;
  readonly op: Op;
  readonly fixup: boolean;
}

/**
 * One canonical entry: its seq, the record it names (a replica's when it merged, the
 * deployment's otherwise), the record a Head entry was written for (`headOf`), the visible root
 * after it, and its ops.
 */
export interface Entry {
  readonly seq: number;
  readonly writer: Writer;
  readonly counter: number;
  readonly headOf: HeadOf | undefined;
  /** The field's view root after the entry: carried by a batch's last entry alone, where every feed answer page ends. */
  readonly root: Uint8Array | undefined;
  readonly ops: readonly Canon[];
  /** A text's ops in the v2 canonical form (id form, drops included); every other kind's are `ops`, until wave 3. */
  readonly resolved: readonly Canonical[];
}

/** The replica's record a Head entry was written for. */
export interface HeadOf {
  readonly writer: Writer;
  readonly counter: number;
}

/**
 * What a push answers for one record (§3.1). `merge`, `head`, `none` and `rejected` settle it;
 * `acked` answers a counter at or below what the device acknowledged; `outOfOrder` and `clock`
 * settle nothing and write nothing: the device resends from `readyThrough + 1`, or after
 * advancing its clock past `clock`.
 */
export type Answer =
  | { readonly kind: "merge"; readonly counter: number }
  | { readonly kind: "head"; readonly counter: number }
  | { readonly kind: "none"; readonly counter: number }
  | { readonly kind: "rejected"; readonly counter: number; readonly data: Value | undefined }
  | { readonly kind: "acked"; readonly counter: number }
  | { readonly kind: "outOfOrder"; readonly counter: number; readonly readyThrough: number }
  | { readonly kind: "clock"; readonly counter: number; readonly clock: number };

const ANSWERS = ["merge", "head", "none", "rejected", "acked", "outOfOrder", "clock"] as const;

/** A u64 within a safe integer, as the codec's varint. */
function u64(out: Bytes, value: number): void {
  out.u64(BigInt(value));
}

function readU64(reader: Reader): number {
  const value = reader.u64();
  if (value > BigInt(Number.MAX_SAFE_INTEGER)) reader.refuse("a u64 within a safe integer");
  return Number(value);
}

function writeId(out: Bytes, id: Id): void {
  out.raw(id.bytes);
}

function readId(reader: Reader): Id {
  return Id.decode(reader.take(ID)) ?? reader.refuse("an id");
}

function writeParent(out: Bytes, id: Id | undefined): void {
  if (id === undefined) out.byte(0);
  else {
    out.byte(1);
    writeId(out, id);
  }
}

function readParent(reader: Reader): Id | undefined {
  return reader.bool() ? readId(reader) : undefined;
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

/** `path := step*`, `step := 0x00 lp(key) | 0x01 item` (§2.1), behind the step count. */
export function writePath(out: Bytes, path: Path): void {
  out.count(path.length);
  for (const step of path) {
    if ("key" in step) {
      out.byte(0);
      out.str(step.key);
    } else {
      out.byte(1);
      writeId(out, step.item);
    }
  }
}

export function readPath(reader: Reader): Path {
  const count = reader.count();
  const path: Step[] = [];
  for (let at = 0; at < count; at++)
    path.push(reader.tag(2) === 0 ? { key: reader.str() } : { item: readId(reader) });
  return path;
}

/**
 * The key every container and lane is held under: each step as text, never encoded, since a
 * lookup per item is the compile's hottest path.
 */
export function pathKey(path: Path): string {
  let out = "";
  // A key's length before it, so no key spells a step boundary.
  for (const step of path)
    out += "key" in step ? `/k${step.key.length}:${step.key}` : `/i${step.item.key}`;
  return out;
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

/**
 * Whether an edit names a position in its container, which means another place in a state that
 * differs from the one it was authored on; a keyed edit (an assignment, a set's member, a count's
 * difference, a cell's value) means the same on any state.
 */
export function positional(edit: Edit): boolean {
  const kind = edit.change.kind;
  return (
    kind === "insert" ||
    kind === "delete" ||
    kind === "mark" ||
    kind === "place" ||
    kind === "retract" ||
    kind === "move"
  );
}

function writeEdit(out: Bytes, edit: Edit): void {
  writePath(out, edit.path);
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
        writeId(out, first);
        out.u32(count);
      }
      break;
    case "place":
      out.byte(3);
      writeParent(out, change.parent);
      out.u32(change.rank);
      out.count(change.values.length);
      for (const value of change.values) out.value(value);
      break;
    case "retract":
      out.byte(4);
      writeParent(out, change.parent);
      out.u32(change.rank);
      writeId(out, change.id);
      break;
    case "move":
      out.byte(5);
      writeParent(out, change.from);
      out.u32(change.at);
      writeParent(out, change.to);
      out.u32(change.rank);
      writeId(out, change.id);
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

function readChange(reader: Reader): Change {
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
      for (let at = 0; at < count; at++) covers.push([readId(reader), reader.u32()]);
      return { kind: "mark", from, to, key, value, covers };
    }
    case 3: {
      const parent = readParent(reader);
      const rank = reader.u32();
      const count = reader.count();
      const values: Value[] = [];
      for (let at = 0; at < count; at++) values.push(reader.value());
      return { kind: "place", parent, rank, values };
    }
    case 4:
      return {
        kind: "retract",
        parent: readParent(reader),
        rank: reader.u32(),
        id: readId(reader),
      };
    case 5:
      return {
        kind: "move",
        from: readParent(reader),
        at: reader.u32(),
        to: readParent(reader),
        rank: reader.u32(),
        id: readId(reader),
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

function writeEdits(out: Bytes, edits: readonly Edit[]): void {
  out.count(edits.length);
  for (const edit of edits) writeEdit(out, edit);
}

function readEdits(reader: Reader): Edit[] {
  const count = reader.count();
  const edits: Edit[] = [];
  for (let at = 0; at < count; at++) {
    const path = readPath(reader);
    edits.push({ path, change: readChange(reader) });
  }
  return edits;
}

/**
 * The edits' bytes alone: what the deployment's compile must reproduce (model A), and what a
 * record's claim names its field's ops by.
 */
export function editBytes(edits: readonly Edit[]): Uint8Array {
  return Bytes.encode((out) => writeEdits(out, edits));
}

export function decodeEdits(bytes: Uint8Array): Edit[] {
  const reader = new Reader(bytes);
  const edits = readEdits(reader);
  reader.finish();
  return edits;
}

function writeEditsOf(out: Bytes, edits: Edits): void {
  if (edits.kind === "resolved") {
    out.byte(0);
    writeResolved(out, edits.edits);
  } else {
    out.byte(1);
    out.raw(edits.view);
    writeEdits(out, edits.edits);
  }
}

function readEditsOf(reader: Reader): Edits {
  if (reader.tag(2) === 0) return { kind: "resolved", edits: readResolved(reader) };
  const view = reader.take(32).slice();
  return { kind: "positional", view, edits: readEdits(reader) };
}

function writeResolved(out: Bytes, edits: readonly Resolved[]): void {
  out.count(edits.length);
  for (const edit of edits) edit.write(out);
}

function readResolved(reader: Reader): Resolved[] {
  const count = reader.count();
  const edits: Resolved[] = [];
  for (let at = 0; at < count; at++) edits.push(Resolved.read(reader));
  return edits;
}

/** A field's positional edits: none for a text, whose edits are resolved. */
export function positionalEdits(edits: Edits): readonly Edit[] {
  return edits.kind === "positional" ? edits.edits : [];
}

/** A field's edits' bytes, the tag first: what a record's claim names the field by. */
export function editsBytes(edits: Edits): Uint8Array {
  return Bytes.encode((out) => writeEditsOf(out, edits));
}

/**
 * A text's resolved edits as a `records` row keeps them and model A compares them:
 * `count v2edit*`.
 */
export function resolvedBytes(edits: readonly Resolved[]): Uint8Array {
  return Bytes.encode((out) => writeResolved(out, edits));
}

export function decodeResolved(bytes: Uint8Array): Resolved[] {
  const reader = new Reader(bytes);
  const edits = readResolved(reader);
  reader.finish();
  return edits;
}

/** The scalars and items a field's edits mint. */
export function writeMinted(write: Write): number {
  const edits = write.edits;
  return edits.kind === "resolved"
    ? edits.edits.reduce((sum, edit) => sum + edit.minted, 0)
    : edits.edits.reduce((sum, edit) => sum + minted(edit), 0);
}

/** The scalars and items a record mints, across its fields. */
export function recordMinted(record: Record): number {
  return record.fields.reduce((sum, write) => sum + writeMinted(write), 0);
}

/** The edits across every field: what the record's bound on commands counts. */
export function recordCommands(record: Record): number {
  return record.fields.reduce((sum, write) => sum + write.edits.edits.length, 0);
}

export function encodeRecord(record: Record): Uint8Array {
  return Bytes.encode((out) => {
    u64(out, record.counter);
    u64(out, record.clock);
    u64(out, record.since);
    out.count(record.fields.length);
    for (const write of record.fields) {
      out.bytes(write.field);
      u64(out, write.base);
      if (write.cap === undefined) out.byte(0);
      else {
        out.byte(1);
        out.raw(write.cap);
      }
      writeEditsOf(out, write.edits);
      if (write.sig === undefined) out.byte(0);
      else {
        out.byte(1);
        out.raw(write.sig);
      }
    }
  });
}

export function decodeRecord(bytes: Uint8Array): Record {
  const reader = new Reader(bytes);
  const counter = readU64(reader);
  const clock = readU64(reader);
  const since = readU64(reader);
  const count = reader.count();
  const fields: Write[] = [];
  for (let at = 0; at < count; at++) {
    const field = reader.bytes().slice();
    const base = readU64(reader);
    const cap = reader.bool() ? reader.take(16).slice() : undefined;
    const edits = readEditsOf(reader);
    const sig = reader.bool() ? reader.take(64).slice() : undefined;
    fields.push({ field, base, cap, edits, sig });
  }
  reader.finish();
  return { counter, clock, since, fields };
}

/**
 * A Head entry's record as its log row keeps it beside the entry and the feed answers it
 * (`heads[].own`): the base it was authored on, the first clock it minted, its positional edits,
 * its repairs in their own encoding (`count fix*`, `component/sequenced/owns.ts`; none is `[0]`), and
 * a text's edits in the v2 record form. Its writer's branch places it under the record's Head writer,
 * as its own.
 */
export interface HeadRecord {
  readonly base: number;
  readonly clock: number;
  readonly edits: readonly Edit[];
  readonly fixes: Uint8Array;
  readonly resolved: readonly Resolved[];
}

export function encodeHead(head: HeadRecord): Uint8Array {
  return Bytes.encode((out) => {
    u64(out, head.base);
    u64(out, head.clock);
    out.bytes(editBytes(head.edits));
    out.bytes(head.fixes);
    writeResolved(out, head.resolved);
  });
}

export function decodeHead(bytes: Uint8Array): HeadRecord {
  const reader = new Reader(bytes);
  const base = readU64(reader);
  const clock = readU64(reader);
  const edits = decodeEdits(reader.bytes());
  const fixes = reader.bytes().slice();
  const resolved = readResolved(reader);
  reader.finish();
  return { base, clock, edits, fixes, resolved };
}

function writeCanon(out: Bytes, canon: Canon): void {
  writePath(out, canon.path);
  out.bool(canon.fixup);
  const op = canon.op;
  switch (op.kind) {
    case "insert":
      out.byte(0);
      out.u32(op.rank);
      writeParent(out, op.left);
      writeId(out, op.first);
      out.str(op.text);
      break;
    case "delete":
      out.byte(1);
      out.u32(op.rank);
      out.u32(op.len);
      writeId(out, op.first);
      break;
    case "mark":
      out.byte(2);
      out.u32(op.rank);
      out.u32(op.len);
      out.str(op.key);
      writeValue(out, op.value);
      writeId(out, op.first);
      writeId(out, op.last);
      break;
    case "place":
      out.byte(3);
      writeParent(out, op.parent);
      out.u32(op.rank);
      writeParent(out, op.left);
      out.count(op.items.length);
      for (const [id, value] of op.items) {
        writeId(out, id);
        writeValue(out, value);
      }
      break;
    case "unplace":
      out.byte(4);
      writeParent(out, op.parent);
      out.u32(op.rank);
      out.u32(op.len);
      writeId(out, op.first);
      out.bool(op.retract);
      break;
    case "assign":
      out.byte(5);
      out.str(op.key);
      out.value(op.value);
      break;
    case "unset":
      out.byte(6);
      out.str(op.key);
      break;
    case "add":
      out.byte(7);
      out.value(op.value);
      break;
    case "remove":
      out.byte(8);
      out.value(op.value);
      break;
    case "count":
      out.byte(9);
      out.f64(op.value);
      break;
    case "cell":
      out.byte(10);
      out.value(op.value);
      break;
    case "clear":
      out.byte(11);
      break;
  }
}

function readOp(reader: Reader): Op {
  switch (reader.tag(12)) {
    case 0:
      return {
        kind: "insert",
        rank: reader.u32(),
        left: readParent(reader),
        first: readId(reader),
        text: reader.str(),
      };
    case 1:
      return { kind: "delete", rank: reader.u32(), len: reader.u32(), first: readId(reader) };
    case 2:
      return {
        kind: "mark",
        rank: reader.u32(),
        len: reader.u32(),
        key: reader.str(),
        value: readValue(reader),
        first: readId(reader),
        last: readId(reader),
      };
    case 3: {
      const parent = readParent(reader);
      const rank = reader.u32();
      const left = readParent(reader);
      const count = reader.count();
      const items: (readonly [Id, Value | undefined])[] = [];
      for (let at = 0; at < count; at++) items.push([readId(reader), readValue(reader)]);
      return { kind: "place", parent, rank, left, items };
    }
    case 4:
      return {
        kind: "unplace",
        parent: readParent(reader),
        rank: reader.u32(),
        len: reader.u32(),
        first: readId(reader),
        retract: reader.bool(),
      };
    case 5:
      return { kind: "assign", key: reader.str(), value: reader.value() };
    case 6:
      return { kind: "unset", key: reader.str() };
    case 7:
      return { kind: "add", value: reader.value() };
    case 8:
      return { kind: "remove", value: reader.value() };
    case 9:
      return { kind: "count", value: reader.f64() };
    case 10:
      return { kind: "cell", value: reader.value() };
    default:
      return { kind: "clear" };
  }
}

export function encodeEntry(entry: Entry): Uint8Array {
  return Bytes.encode((out) => {
    u64(out, entry.seq);
    out.raw(entry.writer.bytes);
    u64(out, entry.counter);
    if (entry.headOf === undefined) out.byte(0);
    else {
      out.byte(1);
      out.raw(entry.headOf.writer.bytes);
      u64(out, entry.headOf.counter);
    }
    if (entry.root === undefined) out.byte(0);
    else {
      out.byte(1);
      out.raw(entry.root);
    }
    out.count(entry.ops.length);
    for (const op of entry.ops) writeCanon(out, op);
    out.count(entry.resolved.length);
    for (const op of entry.resolved) op.write(out);
  });
}

export function decodeEntry(bytes: Uint8Array): Entry {
  const reader = new Reader(bytes);
  const seq = readU64(reader);
  const writer = new Writer(reader.take(WRITER).slice());
  const counter = readU64(reader);
  const headOf = reader.bool()
    ? { writer: new Writer(reader.take(WRITER).slice()), counter: readU64(reader) }
    : undefined;
  const root = reader.bool() ? reader.take(32).slice() : undefined;
  const count = reader.count();
  const ops: Canon[] = [];
  for (let at = 0; at < count; at++) {
    const path = readPath(reader);
    const fixup = reader.bool();
    ops.push({ path, fixup, op: readOp(reader) });
  }
  const resolved: Canonical[] = [];
  const held = reader.count();
  for (let at = 0; at < held; at++) resolved.push(Canonical.read(reader));
  reader.finish();
  return { seq, writer, counter, headOf, root, ops, resolved };
}

export function encodeAnswer(answer: Answer): Uint8Array {
  return Bytes.encode((out) => {
    out.byte(ANSWERS.indexOf(answer.kind));
    u64(out, answer.counter);
    if (answer.kind === "rejected") writeValue(out, answer.data);
    else if (answer.kind === "outOfOrder") u64(out, answer.readyThrough);
    else if (answer.kind === "clock") u64(out, answer.clock);
  });
}

export function decodeAnswer(bytes: Uint8Array): Answer {
  const reader = new Reader(bytes);
  const kind = ANSWERS[reader.tag(ANSWERS.length)] ?? "merge";
  const counter = readU64(reader);
  let answer: Answer;
  switch (kind) {
    case "rejected":
      answer = { kind, counter, data: readValue(reader) };
      break;
    case "outOfOrder":
      answer = { kind, counter, readyThrough: readU64(reader) };
      break;
    case "clock":
      answer = { kind, counter, clock: readU64(reader) };
      break;
    default:
      answer = { kind, counter };
  }
  reader.finish();
  return answer;
}
