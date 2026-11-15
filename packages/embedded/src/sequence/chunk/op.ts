/**
 * A record's ops in keys, and the answer that carries what was logged.
 *
 * ```text
 * row     = uv(ops) op*
 * op      = 0 spans lp(text)                  -- an insert: its chars in span order
 *         | 1 spans                           -- a delete
 *         | 2 lp(mark key) opt(value) spans   -- a mark; none clears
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
    };

/** A record as the deployment logged it. */
export interface Logged {
  readonly counter: number;
  readonly ops: readonly Op[];
}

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
    }
  }
};

const read = (reader: Reader): Op[] => {
  const n = reader.count();
  const ops: Op[] = [];
  for (let at = 0; at < n; at++) {
    const tag = reader.tag(3);
    if (tag === 0) {
      const spans = Spelling.readSpans(reader);
      const text = reader.str();
      let len = 0;
      for (const span of spans) len += span.len;
      if (Scalars.count(text) !== len) reader.refuse("an insert's text as long as its spans");
      ops.push({ kind: "insert", spans, text });
    } else if (tag === 1) ops.push({ kind: "delete", spans: Spelling.readSpans(reader) });
    else {
      const key = reader.str();
      const value = Codec.readOptValue(reader);
      ops.push({ kind: "mark", key, value, spans: Spelling.readSpans(reader) });
    }
  }
  return ops;
};

/** One record's ops as a row spells them. Its writer is the push's, so the row names it as `own`
 * until the field gives it an index, and every other writer by index. */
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
