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
 *         | 9 change                          -- a keyed value's (`keyed.ts`)
 * parent  = opt(slot zig(counter))            -- none: a root
 * answer  = uv(records) (zig(counter) uv(ops) op*)* router
 * ```
 *
 * One span codec serves the three (spikes-review F12). An answer carries each record's logged ops
 * (spikes-review F3, F6) and the router entries its rows name, so a device whose head is older
 * than a re-key places them. `crates/sequence/src/chunk/op.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Codec } from "../v2/codec";
import { Spelling } from "./codec";
import { type Item, ItemId, Items } from "./items";
import type { OWN } from "./key";
import { type Edit, Edits } from "./edits";
import { type Entry, Router } from "./router";
import { Scalars, type Span } from "./text";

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
   * container itself; its spans are none. */
  | {
      readonly kind: "keyed";
      readonly path: readonly string[];
      readonly edit: Edit;
      readonly spans: readonly Span[];
    };

/** A record as the deployment logged it. */
export interface Logged {
  readonly counter: number;
  readonly ops: readonly Op[];
}

const writeParent = (out: Bytes, parent: ItemId | undefined): void => {
  out.bool(parent !== undefined);
  parent?.write(out);
};

const readParent = (reader: Reader): ItemId | undefined =>
  reader.bool() ? ItemId.read(reader, true) : undefined;

/** A put's spans and its items, one a key. */
const readPut = (reader: Reader): [Span[], Item[]] => {
  const spans = Spelling.readSpans(reader);
  let n = 0;
  for (const span of spans) n += span.len;
  const items: Item[] = [];
  for (let index = 0; index < n; index++) items.push(Items.read(reader, true));
  return [spans, items];
};

/** A move's one key. */
const readOne = (reader: Reader): Span => {
  const [span, ...rest] = Spelling.readSpans(reader);
  if (span?.len !== 1 || rest.length > 0) reader.refuse("a move's one key");
  return span;
};

const write = (out: Bytes, ops: readonly Op[]): void => {
  out.count(ops.length);
  for (const op of ops) {
    switch (op.kind) {
      case "insert":
        out.u32(0);
        Spelling.spans(out, op.spans);
        out.str(op.text);
        break;
      case "delete":
        out.u32(1);
        Spelling.spans(out, op.spans);
        break;
      case "mark":
        out.u32(2);
        out.str(op.key);
        Codec.optValue(out, op.value);
        Spelling.spans(out, op.spans);
        break;
      case "put":
        out.u32(3);
        Spelling.spans(out, op.spans);
        for (const item of op.items) Items.write(out, item);
        break;
      case "drop":
        out.u32(4);
        op.id.write(out);
        break;
      case "move":
        out.u32(5);
        op.id.write(out);
        Spelling.spans(out, op.spans);
        break;
      case "set":
        out.u32(6);
        op.id.write(out);
        out.str(op.key);
        Codec.optValue(out, op.value);
        break;
      case "nest":
        out.u32(7);
        writeParent(out, op.parent);
        Spelling.spans(out, op.spans);
        for (const item of op.items) Items.write(out, item);
        break;
      case "hang":
        out.u32(8);
        op.id.write(out);
        writeParent(out, op.parent);
        Spelling.spans(out, op.spans);
        break;
      case "keyed":
        out.u32(9);
        out.count(op.path.length);
        for (const key of op.path) out.str(key);
        Edits.encode(out, op.edit);
    }
  }
};

const read = (reader: Reader): Op[] => {
  const n = reader.count();
  const ops: Op[] = [];
  for (let at = 0; at < n; at++) {
    const tag = reader.tag(10);
    if (tag === 0) {
      const spans = Spelling.readSpans(reader);
      const text = reader.str();
      let len = 0;
      for (const span of spans) len += span.len;
      if (Scalars.count(text) !== len) reader.refuse("an insert's text as long as its spans");
      ops.push({ kind: "insert", spans, text });
    } else if (tag === 1) ops.push({ kind: "delete", spans: Spelling.readSpans(reader) });
    else if (tag === 2) {
      const key = reader.str();
      const value = Codec.readOptValue(reader);
      ops.push({ kind: "mark", key, value, spans: Spelling.readSpans(reader) });
    } else if (tag === 3) {
      const [spans, items] = readPut(reader);
      ops.push({ kind: "put", spans, items });
    } else if (tag === 4) ops.push({ kind: "drop", id: ItemId.read(reader, true), spans: [] });
    else if (tag === 5) {
      const id = ItemId.read(reader, true);
      ops.push({ kind: "move", id, spans: [readOne(reader)] });
    } else if (tag === 6) {
      const id = ItemId.read(reader, true);
      const key = reader.str();
      ops.push({ kind: "set", id, key, value: Codec.readOptValue(reader), spans: [] });
    } else if (tag === 7) {
      const parent = readParent(reader);
      const [spans, items] = readPut(reader);
      ops.push({ kind: "nest", parent, spans, items });
    } else if (tag === 8) {
      const id = ItemId.read(reader, true);
      const parent = readParent(reader);
      ops.push({ kind: "hang", id, parent, spans: [readOne(reader)] });
    } else {
      const n = reader.count();
      const path: string[] = [];
      for (let step = 0; step < n; step++) path.push(reader.str());
      ops.push({ kind: "keyed", path, edit: Edits.decode(reader), spans: [] });
    }
  }
  return ops;
};

/** One record's ops as a row spells them. Its writer is the push's, so the row names it by its
 * place in the call's table, {@link OWN}, until the field gives it an index, and every other
 * writer by index. */
export class Row {
  constructor(readonly ops: readonly Op[]) {}

  encode(): Uint8Array {
    const out = new Bytes();
    write(out, this.ops);
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array): Row {
    const reader = new Reader(bytes);
    const ops = read(reader);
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

  encode(): Uint8Array {
    const out = new Bytes();
    out.count(this.logged.length);
    for (const logged of this.logged) {
      out.i64(logged.counter);
      write(out, logged.ops);
    }
    new Router(this.router).write(out);
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array): Answer {
    const reader = new Reader(bytes);
    const n = reader.count();
    const logged: Logged[] = [];
    for (let at = 0; at < n; at++) {
      const counter = reader.i64();
      logged.push({ counter, ops: read(reader) });
    }
    const router = Router.read(reader).entries;
    reader.finish();
    return new Answer(logged, router);
  }
}
