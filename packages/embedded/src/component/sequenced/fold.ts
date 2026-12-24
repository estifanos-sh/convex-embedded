/** {@link Listed} */
import encoded from "../../../dist/wasm/sequence.wasm";
import type { Value } from "convex/values";

import { EmbeddedInadmissibleError, EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Frontier } from "../../sequence/fold/frontier";
import { type Op, Row } from "../../sequence/fold/row";
import type { Kind } from "../../sequence/schema";
import { WRITER, Writer } from "../../sequence/writer";
import type { Listed } from "../../../../../docs/spec/fields/log.yaml";
import type { Typed } from "../../../../../docs/spec/principles.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";

type Dot = readonly [Writer, number];

const VERB = {
  open: 0,
  apply: 1,
  spend: 2,
  frontier: 3,
  value: 4,
  encode: 5,
  write: 6,
  settle: 7,
} as const;

const TAGS = {
  value: 0,
  text: 1,
  rich: 2,
  list: 3,
  tree: 4,
  map: 5,
  set: 6,
  count: 7,
  cell: 8,
} as const satisfies Record<Kind["kind"], number>;

const LIMITED = 2;

const writeKind = (out: Bytes, kind: Kind): void => {
  out.byte(TAGS[kind.kind]);
  if (kind.kind === "list" || kind.kind === "tree") writeKind(out, kind.item);
  if (kind.kind !== "map") return;
  out.count(kind.fields.length);
  for (const [name, field] of kind.fields) {
    out.str(name);
    writeKind(out, field);
  }
};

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

  static #module: WebAssembly.Module | undefined;

  readonly #memory: WebAssembly.Memory;
  readonly #room: (length: number) => unknown;
  readonly #answer: () => unknown;

  constructor(kind: Kind, level: number, base?: Uint8Array) {
    Fold.#module ??= new WebAssembly.Module(
      Uint8Array.from(atob(encoded), (unit) => unit.charCodeAt(0)),
    );
    const module = Fold.#module;
    const { memory, room, call } = Fold.#untrapped(() => new WebAssembly.Instance(module)).exports;
    if (
      !(memory instanceof WebAssembly.Memory) ||
      typeof room !== "function" ||
      typeof call !== "function"
    )
      throw new EmbeddedInvariantError("sequence: a module without its exports");
    this.#memory = memory;
    this.#room = (length) => room(length);
    this.#answer = () => call();
    this.#call(VERB.open, (out) => {
      writeKind(out, kind);
      out.u32(level);
      out.bool(base !== undefined);
      if (base !== undefined) out.bytes(base);
    });
  }

  /** {@link Typed} */
  static #untrapped<T>(this: void, step: () => T): T {
    try {
      return step();
    } catch (error) {
      throw new EmbeddedInvariantError(`sequence: the engine trapped: ${String(error)}`);
    }
  }

  static decode(this: void, kind: Kind, level: number, bytes: Uint8Array): Fold {
    return new Fold(kind, level, bytes);
  }

  apply(row: Row): void {
    this.#call(VERB.apply, (out) => out.raw(row.encode()));
  }

  spend(writer: Writer, counter: number): void {
    this.#call(VERB.spend, (out) => writeDot(out, [writer, counter]));
  }

  frontier(): Frontier {
    const reader = this.#call(VERB.frontier);
    return new Frontier(
      Array.from({ length: reader.count() }, (): [Writer, number] => [
        new Writer(reader.take(WRITER).slice()),
        Number(reader.u64()),
      ]),
    );
  }

  value(frontier: Frontier | undefined): Value {
    return this.#call(VERB.value, (out) => writeSeen(out, frontier)).value();
  }

  encode(): Uint8Array {
    return this.#call(VERB.encode).rest;
  }

  write(frontier: Frontier | undefined, dot: Dot, mint: Dot, written: Value): readonly Op[] {
    const reader = this.#call(VERB.write, (out) => {
      writeSeen(out, frontier);
      writeDot(out, dot);
      writeDot(out, mint);
      out.value(written);
    });
    return Row.decode(reader.rest).ops;
  }

  settle(writer: Writer, counter: number, stamp: number): void {
    this.#call(VERB.settle, (out) => {
      writeDot(out, [writer, counter]);
      out.u64(BigInt(stamp));
    });
  }

  #call(verb: (typeof VERB)[keyof typeof VERB], write?: (out: Bytes) => void): Reader {
    const input = Bytes.encode((out) => {
      out.byte(verb);
      write?.(out);
    });
    const from = Fold.#untrapped(() => {
      const at = Number(this.#room(input.length));
      new Uint8Array(this.#memory.buffer, at, input.length).set(input);
      return Number(this.#answer());
    });
    const length = new DataView(this.#memory.buffer).getUint32(from, true);
    const reader = new Reader(new Uint8Array(this.#memory.buffer, from + 4, length).slice());
    const status = reader.byte();
    if (status === 0) return reader;
    const message = reader.str();
    if (status === LIMITED) throw new EmbeddedInadmissibleError("limitExceeded", { message });
    throw new EmbeddedInvariantError(message);
  }
}
