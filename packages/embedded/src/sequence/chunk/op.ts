/** {@link Table} */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { readOptValue, writeOptValue } from "../codec";
import { Glossary } from "./codec";
import type { Names } from "./names";
import type { Tie } from "./tie";
import { type Item, ItemId, readItem, writeItem } from "./items";
import { type Edit, Edits } from "./edits";
import { type Entry, Router } from "./router";
import { type Span } from "./text";
import { countScalars } from "./scalars";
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
  | { readonly kind: "put"; readonly spans: readonly Span[]; readonly items: readonly Item[] }
  | { readonly kind: "drop"; readonly id: ItemId; readonly spans: readonly Span[] }
  | { readonly kind: "move"; readonly id: ItemId; readonly spans: readonly Span[] }
  // docs/spec/fields/kinds.yaml, Diff
  | {
      readonly kind: "set";
      readonly id: ItemId;
      readonly key: string;
      readonly value: Value | undefined;
      readonly spans: readonly Span[];
    }
  | {
      readonly kind: "nest";
      readonly parent: ItemId | undefined;
      readonly spans: readonly Span[];
      readonly items: readonly Item[];
    }
  | {
      readonly kind: "hang";
      readonly id: ItemId;
      readonly parent: ItemId | undefined;
      readonly spans: readonly Span[];
    }
  | {
      readonly kind: "keyed";
      /** {@link Holds} */
      readonly item?: ItemId;
      readonly path: readonly string[];
      readonly edit: Edit;
      readonly spans: readonly Span[];
    }
  /** {@link Ahead} */
  | { readonly kind: "ahead"; readonly op: Op; readonly spans: readonly Span[] };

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

const readPut = (reader: Reader, names: Names): [Span[], Item[]] => {
  const spans = Glossary.readSpans(reader, names);
  let n = 0;
  for (const span of spans) n += span.len;
  const items: Item[] = [];
  for (let index = 0; index < n; index++) items.push(readItem(reader, names));
  return [spans, items];
};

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
      writeOptValue(out, op.value);
      Glossary.spans(out, op.spans, names);
      break;
    case "put":
      out.u32(3);
      Glossary.spans(out, op.spans, names);
      for (const item of op.items) writeItem(out, item, names);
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
      writeOptValue(out, op.value);
      break;
    case "nest":
      out.u32(7);
      writeParent(out, op.parent, names);
      Glossary.spans(out, op.spans, names);
      for (const item of op.items) writeItem(out, item, names);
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

/** {@link Ahead} */
const readOp = (reader: Reader, names: Names): Op => {
  const tag = reader.tag(11);
  if (tag === 0) {
    const spans = Glossary.readSpans(reader, names);
    const text = reader.str();
    let len = 0;
    for (const span of spans) len += span.len;
    if (countScalars(text) !== len) reader.refuse("an insert's text as long as its spans");
    return { kind: "insert", spans, text };
  }
  if (tag === 1) return { kind: "delete", spans: Glossary.readSpans(reader, names) };
  if (tag === 2) {
    const key = reader.str();
    const value = readOptValue(reader);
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
    return { kind: "set", id, key, value: readOptValue(reader), spans: [] };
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

export class Row {
  static readonly OWN = 1;

  constructor(readonly ops: readonly Op[]) {}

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

export class Answer {
  constructor(
    readonly logged: readonly Logged[],
    readonly router: readonly Entry[],
  ) {}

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
