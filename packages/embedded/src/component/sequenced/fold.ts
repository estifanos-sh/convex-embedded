/** {@link Listed} */
import type { Value } from "convex/values";

import type { Writer as Bytes } from "../../lib/writer";
import { Engine, writeKind } from "../engine";
import { Frontier } from "../../sequence/fold/frontier";
import { type Op, Row } from "../../sequence/fold/row";
import type { Kind } from "../../sequence/schema";
import { WRITER, Writer } from "../../sequence/writer";
import type { Listed } from "../../../../../docs/spec/fields/log.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";

type Dot = readonly [Writer, number];

const writeDot = (out: Bytes, [writer, counter]: Dot): void => {
  out.raw(writer.bytes);
  out.u64(BigInt(counter));
};

const writeSeen = (out: Bytes, frontier: Frontier | undefined): void => {
  out.bool(frontier !== undefined);
  if (frontier === undefined) return;
  out.count(frontier.entries.length);
  for (const entry of frontier.entries) writeDot(out, entry);
};

export class Fold {
  /** {@link Depth} */
  static readonly TOP = 2;

  readonly #engine = new Engine();

  constructor(kind: Kind, level: number, base?: Uint8Array) {
    this.#engine.call("open", (out) => {
      writeKind(out, kind);
      out.u32(level);
      out.bool(base !== undefined);
      if (base !== undefined) out.bytes(base);
    });
  }

  static decode(this: void, kind: Kind, level: number, bytes: Uint8Array): Fold {
    return new Fold(kind, level, bytes);
  }

  apply(row: Row): void {
    this.#engine.call("apply", (out) => out.raw(row.encode()));
  }

  spend(writer: Writer, counter: number): void {
    this.#engine.call("spend", (out) => writeDot(out, [writer, counter]));
  }

  frontier(): Frontier {
    const reader = this.#engine.call("frontier");
    return new Frontier(
      Array.from({ length: reader.count() }, (): [Writer, number] => [
        new Writer(reader.take(WRITER).slice()),
        Number(reader.u64()),
      ]),
    );
  }

  value(frontier: Frontier | undefined): Value {
    return this.#engine.call("value", (out) => writeSeen(out, frontier)).value();
  }

  encode(): Uint8Array {
    return this.#engine.call("encode").rest;
  }

  write(frontier: Frontier | undefined, dot: Dot, mint: Dot, written: Value): readonly Op[] {
    const reader = this.#engine.call("write", (out) => {
      writeSeen(out, frontier);
      writeDot(out, dot);
      writeDot(out, mint);
      out.value(written);
    });
    return Row.decode(reader.rest).ops;
  }

  settle(writer: Writer, counter: number, stamp: number): void {
    this.#engine.call("settle", (out) => {
      writeDot(out, [writer, counter]);
      out.u64(BigInt(stamp));
    });
  }
}
