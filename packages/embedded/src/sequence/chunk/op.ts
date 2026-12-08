/**
 * A record's ops in keys, and the answer that carries what was logged.
 *
 * ```text
 * row     = uv(ops) op*
 * op      = 0 spans lp(text)                  -- an insert: its chars in span order
 *         | 1 spans                           -- a delete
 *         | 2 lp(mark key) opt(value) spans   -- a mark; none clears
 *         | 3 spans (slot zig(counter) value)* -- a list's put: an item a key, in span order
 *         | 4 slot zig(counter)                -- a drop: the item, wherever it stands
 *         | 5 slot zig(counter) spans          -- a move: the item to the one key it names
 *         | 6 slot zig(counter) lp(key) opt(value) -- a set: one key of the item; none unsets it
 *         | 7 parent spans (slot zig(counter) value)* -- a tree's put: nodes of one parent
 *         | 8 slot zig(counter) parent spans  -- a tree's move: the node under its parent, to one key
 *         | 9 opt(slot zig(counter)) change   -- a keyed value's (`keyed.ts`), in an object item
 *                                               of a list or tree where it names one by id
 *         | 10 op                             -- a delete, drop or move ahead of what it names
 * parent  = opt(slot zig(counter))            -- none: a root
 * answer  = uv(records) (zig(counter) uv(ops) op*)* router
 * ```
 *
 * A row and an answer are spelled against the name table of the call that carries them
 * ({@link Table}): a place below its length is a name, an index past it (`codec.ts`), so the
 * table's length is what reads them.
 *
 * One span codec serves the three (spikes-review F12). An answer carries each record's logged ops
 * (spikes-review F3, F6) and the router entries its rows name, so a device whose head is older
 * than a re-key places them. `crates/sequence/src/chunk/op.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Codec } from "../codec";
import { Glossary } from "./codec";
import type { Names } from "./names";
import type { Tie } from "./tie";
import { type Item, ItemId, Items } from "./items";
import type { OWN } from "./key";
import { type Edit, Edits } from "./edits";
import { type Entry, Router } from "./router";
import { Scalars, type Span } from "./text";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";
import type { Ahead } from "../../../../../docs/spec/sync/peers.yaml";
import type { Holds } from "../../../../../docs/spec/fields/merge.yaml";

export type Op =
  | { readonly kind: "insert"; readonly spans: readonly Span[]; readonly text: string }
  | { readonly kind: "delete"; readonly spans: readonly Span[] }
  | {
      readonly kind: "mark";
      readonly key: string;
      readonly value: Value | undefined;
      readonly spans: readonly Span[];
    }
  /** Items at the keys `spans` name, one an item. */
  | { readonly kind: "put"; readonly spans: readonly Span[]; readonly items: readonly Item[] }
  /** A drop and a set name their item by id alone: their spans are none. */
  | { readonly kind: "drop"; readonly id: ItemId; readonly spans: readonly Span[] }
  /** The item to the key its one span names, one long. */
  | { readonly kind: "move"; readonly id: ItemId; readonly spans: readonly Span[] }
  /** One key of an object item: assigned, or unset when there is no value
   * (docs/spec/fields/kinds.yaml, Diff). */
  | {
      readonly kind: "set";
      readonly id: ItemId;
      readonly key: string;
      readonly value: Value | undefined;
      readonly spans: readonly Span[];
    }
  /** A tree's nodes at the keys `spans` name, one a node, each a child of `parent`, none for a
   * root. */
  | {
      readonly kind: "nest";
      readonly parent: ItemId | undefined;
      readonly spans: readonly Span[];
      readonly items: readonly Item[];
    }
  /** A tree's node under `parent`, none for a root, to the key its one span names, one long. */
  | {
      readonly kind: "hang";
      readonly id: ItemId;
      readonly parent: ItemId | undefined;
      readonly spans: readonly Span[];
    }
  /** A keyed value's edit at the path of declared keys and the key it names, none for the
   * container itself; in a list or a tree, of the declared keys of the object item `item` names,
   * wherever it stands. Its spans are none. */
  | {
      readonly kind: "keyed";
      /** The item whose own entries the edit is at, none in a keyed container ({@link Holds}). */
      readonly item?: ItemId;
      readonly path: readonly string[];
      readonly edit: Edit;
      readonly spans: readonly Span[];
    }
  /** A delete, a drop or a move of what another member's session row placed, which may fold
   * before that row: what it names and the field does not hold is kept for it ({@link Ahead}).
   * Its spans are its op's. */
  | { readonly kind: "ahead"; readonly op: Op; readonly spans: readonly Span[] };

/** A record as the deployment logged it. */
export interface Logged {
  readonly counter: number;
  readonly ops: readonly Op[];
}

const writeParent = (out: Bytes, parent: ItemId | undefined, names: Names): void => {
  out.bool(parent !== undefined);
  parent?.write(out, names);
};

const readParent = (reader: Reader, names: Names): ItemId | undefined =>
  reader.bool() ? ItemId.read(reader, names) : undefined;

/** A put's spans and its items, one a key. */
const readPut = (reader: Reader, names: Names): [Span[], Item[]] => {
  const spans = Glossary.readSpans(reader, names);
  let n = 0;
  for (const span of spans) n += span.len;
  const items: Item[] = [];
  for (let index = 0; index < n; index++) items.push(Items.read(reader, names));
  return [spans, items];
};

/** A move's one key. */
const readOne = (reader: Reader, names: Names): Span => {
  const [span, ...rest] = Glossary.readSpans(reader, names);
  if (span?.len !== 1 || rest.length > 0) reader.refuse("a move's one key");
  return span;
};

const write = (out: Bytes, ops: readonly Op[], names: Names): void => {
  out.count(ops.length);
  for (const op of ops) writeOp(out, op, names);
};

const writeOp = (out: Bytes, op: Op, names: Names): void => {
  switch (op.kind) {
    case "insert":
      out.u32(0);
      Glossary.spans(out, op.spans, names);
      out.str(op.text);
      break;
    case "delete":
      out.u32(1);
      Glossary.spans(out, op.spans, names);
      break;
    case "mark":
      out.u32(2);
      out.str(op.key);
      Codec.optValue(out, op.value);
      Glossary.spans(out, op.spans, names);
      break;
    case "put":
      out.u32(3);
      Glossary.spans(out, op.spans, names);
      for (const item of op.items) Items.write(out, item, names);
      break;
    case "drop":
      out.u32(4);
      op.id.write(out, names);
      break;
    case "move":
      out.u32(5);
      op.id.write(out, names);
      Glossary.spans(out, op.spans, names);
      break;
    case "set":
      out.u32(6);
      op.id.write(out, names);
      out.str(op.key);
      Codec.optValue(out, op.value);
      break;
    case "nest":
      out.u32(7);
      writeParent(out, op.parent, names);
      Glossary.spans(out, op.spans, names);
      for (const item of op.items) Items.write(out, item, names);
      break;
    case "hang":
      out.u32(8);
      op.id.write(out, names);
      writeParent(out, op.parent, names);
      Glossary.spans(out, op.spans, names);
      break;
    case "keyed":
      out.u32(9);
      writeParent(out, op.item, names);
      out.count(op.path.length);
      for (const key of op.path) out.str(key);
      Edits.encode(out, op.edit);
      break;
    case "ahead":
      out.u32(10);
      writeOp(out, op.op, names);
  }
};

const read = (reader: Reader, names: Names): Op[] => {
  const n = reader.count();
  const ops: Op[] = [];
  for (let at = 0; at < n; at++) ops.push(readOp(reader, names));
  return ops;
};

/** One op, an ahead one wrapping only an op it keeps ({@link Ahead}). */
const readOp = (reader: Reader, names: Names): Op => {
  const tag = reader.tag(11);
  if (tag === 0) {
    const spans = Glossary.readSpans(reader, names);
    const text = reader.str();
    let len = 0;
    for (const span of spans) len += span.len;
    if (Scalars.count(text) !== len) reader.refuse("an insert's text as long as its spans");
    return { kind: "insert", spans, text };
  }
  if (tag === 1) return { kind: "delete", spans: Glossary.readSpans(reader, names) };
  if (tag === 2) {
    const key = reader.str();
    const value = Codec.readOptValue(reader);
    return { kind: "mark", key, value, spans: Glossary.readSpans(reader, names) };
  }
  if (tag === 3) {
    const [spans, items] = readPut(reader, names);
    return { kind: "put", spans, items };
  }
  if (tag === 4) return { kind: "drop", id: ItemId.read(reader, names), spans: [] };
  if (tag === 5) {
    const id = ItemId.read(reader, names);
    return { kind: "move", id, spans: [readOne(reader, names)] };
  }
  if (tag === 6) {
    const id = ItemId.read(reader, names);
    const key = reader.str();
    return { kind: "set", id, key, value: Codec.readOptValue(reader), spans: [] };
  }
  if (tag === 7) {
    const parent = readParent(reader, names);
    const [spans, items] = readPut(reader, names);
    return { kind: "nest", parent, spans, items };
  }
  if (tag === 8) {
    const id = ItemId.read(reader, names);
    const parent = readParent(reader, names);
    return { kind: "hang", id, parent, spans: [readOne(reader, names)] };
  }
  if (tag === 10) {
    const op = readOp(reader, names);
    if (op.kind !== "delete" && op.kind !== "drop" && op.kind !== "move" && op.kind !== "hang")
      reader.refuse("a delete, a drop or a move ahead");
    return { kind: "ahead", op, spans: op.spans };
  }
  const item = readParent(reader, names);
  const n = reader.count();
  const path: string[] = [];
  for (let step = 0; step < n; step++) path.push(reader.str());
  const edit = Edits.decode(reader);
  return item === undefined
    ? { kind: "keyed", path, edit, spans: [] }
    : { kind: "keyed", item, path, edit, spans: [] };
};

/** One record's ops as a row spells them, against the name table of the call that carries it: its
 * writer, the push's, by place 0 ({@link OWN}) until the field gives it an index, another writer
 * the field had not indexed by its place, and every other writer by index. */
export class Row {
  /** The places of a call's table that holds its own writer alone, as every device's push does
   * until a session's rows name other writers. */
  static readonly OWN = 1;

  constructor(readonly ops: readonly Op[]) {}

  /** Its bytes against a table of `places` names, its writer's tie `own`, which its own places
   * spell as name place 0 and which no byte of it spells; a name past them is refused. */
  encode(places: number, own: Tie): Uint8Array {
    const out = new Bytes();
    write(out, this.ops, Glossary.table(places, own));
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array, places: number, own: Tie): Row {
    const reader = new Reader(bytes);
    const ops = read(reader, Glossary.table(places, own));
    reader.finish();
    return new Row(ops);
  }
}

/** What a push answers a field: each record's logged ops, and the router entries they name. */
export class Answer {
  constructor(
    readonly logged: readonly Logged[],
    readonly router: readonly Entry[],
  ) {}

  /** Its bytes, each record's ops against its push's table of its own writer alone, whose tie is
   * `own`, one spelling through every record. */
  encode(own: Tie): Uint8Array {
    const out = new Bytes();
    out.count(this.logged.length);
    const names = Glossary.table(Row.OWN, own);
    for (const logged of this.logged) {
      out.i64(logged.counter);
      write(out, logged.ops, names);
    }
    new Router(this.router).write(out);
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array, own: Tie): Answer {
    const reader = new Reader(bytes);
    const n = reader.count();
    const logged: Logged[] = [];
    const names = Glossary.table(Row.OWN, own);
    for (let at = 0; at < n; at++) {
      const counter = reader.i64();
      logged.push({ counter, ops: read(reader, names) });
    }
    const router = Router.read(reader).entries;
    reader.finish();
    return new Answer(logged, router);
  }
}
