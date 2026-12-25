/** {@link Listed} */
import encoded from "../../dist/wasm/sequence.js";
import type { Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { unbase64 } from "../lib/base64";
import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import { checkFits, refuse } from "../sequence/fits";
import type { Change } from "../sequence/op";
import type { Kind } from "../sequence/schema";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";
import type { Listed, Second } from "../../../../docs/spec/fields/log.yaml";
import type { Typed } from "../../../../docs/spec/principles.yaml";

const VERB = {
  open: 0,
  apply: 1,
  spend: 2,
  frontier: 3,
  value: 4,
  encode: 5,
  write: 6,
  settle: 7,
  correct: 8,
  chunks: 9,
  changes: 10,
  windows: 11,
  derive: 12,
} as const;

const STATUS = { answered: 0, invariant: 1, limited: 2, invalid: 3 } as const;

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

export const writeKind = (out: Bytes, kind: Kind): void => {
  out.byte(TAGS[kind.kind]);
  if (kind.kind === "list" || kind.kind === "tree") writeKind(out, kind.item);
  if (kind.kind !== "map") return;
  out.count(kind.fields.length);
  for (const [name, field] of kind.fields) {
    out.str(name);
    writeKind(out, field);
  }
};

/** {@link Diff} */
export interface Window {
  readonly from: number;
  readonly to: number;
  readonly at: number;
  readonly len: number;
}

export class Engine {
  static #module: WebAssembly.Module | undefined;
  static #kept: Engine | undefined;

  readonly #memory: WebAssembly.Memory;
  readonly #room: (length: number) => unknown;
  readonly #answer: () => unknown;
  readonly #full: () => unknown;

  constructor() {
    Engine.#module ??= new WebAssembly.Module(unbase64(encoded));
    const module = Engine.#module;
    const { memory, room, call, full } = Engine.#untrapped(
      () => new WebAssembly.Instance(module),
    ).exports;
    if (
      !(memory instanceof WebAssembly.Memory) ||
      typeof room !== "function" ||
      typeof call !== "function" ||
      typeof full !== "function"
    )
      throw new EmbeddedInvariantError("sequence: a module without its exports");
    this.#memory = memory;
    this.#room = (length) => room(length);
    this.#answer = () => call();
    this.#full = () => full();
  }

  /** {@link Listed} */
  static chunked(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("chunks", write);
  }

  /** {@link Listed} */
  static correct(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("correct", write);
  }

  /** {@link Diff} */
  static changes(
    this: void,
    kind: Kind,
    base: Value | undefined,
    written: Value | undefined,
  ): Change[] {
    const to = written ?? { marks: [], text: "" };
    checkFits(kind, to);
    const reader = Engine.#stateless("changes", (out) => {
      writeKind(out, kind);
      out.value(base ?? null);
      out.value(to);
    });
    return Array.from({ length: reader.count() }, (): Change => {
      reader.count();
      const tag = reader.byte();
      if (tag === 0) return { kind: "insert", rank: reader.u32(), text: reader.str() };
      if (tag === 1) return { kind: "delete", rank: reader.u32(), len: reader.u32() };
      const [from, end, key] = [reader.u32(), reader.u32(), reader.str()];
      const value = reader.bool() ? reader.value() : undefined;
      reader.count();
      return { kind: "mark", from, to: end, key, value, covers: [] };
    });
  }

  /** {@link Diff} */
  static windows(this: void, base: string, written: string): Window[] {
    const reader = Engine.#stateless("windows", (out) => {
      out.str(base);
      out.str(written);
    });
    return Array.from({ length: reader.count() }, () => ({
      from: reader.u32(),
      to: reader.u32(),
      at: reader.u32(),
      len: reader.u32(),
    }));
  }

  /** {@link Second} */
  static derived(this: void, row: Uint8Array, delta: Uint8Array): Uint8Array | undefined {
    const reader = Engine.#stateless("derive", (out) => {
      out.bytes(row);
      out.raw(delta);
    });
    return reader.bool() ? reader.rest : undefined;
  }

  static #stateless(
    verb: "correct" | "chunks" | "changes" | "windows" | "derive",
    write: (out: Bytes) => void,
  ): Reader {
    const engine = Engine.#kept ?? new Engine();
    Engine.#kept = undefined;
    const answered = engine.call(verb, write);
    Engine.#kept = engine;
    return answered;
  }

  /** {@link Typed} */
  static #untrapped<T>(this: void, step: () => T, full?: () => unknown): T {
    try {
      return step();
    } catch (error) {
      if (full?.() === 1) refuse("sequence: the call is past the engine's memory");
      throw new EmbeddedInvariantError(`sequence: the engine trapped: ${String(error)}`);
    }
  }

  call(verb: keyof typeof VERB, write?: (out: Bytes) => void): Reader {
    const input = Bytes.encode((out) => {
      out.byte(VERB[verb]);
      write?.(out);
    });
    const from = Engine.#untrapped(() => {
      const at = Number(this.#room(input.length));
      new Uint8Array(this.#memory.buffer, at, input.length).set(input);
      return Number(this.#answer());
    }, this.#full);
    const length = new DataView(this.#memory.buffer).getUint32(from, true);
    const reader = new Reader(new Uint8Array(this.#memory.buffer, from + 4, length).slice());
    const status = reader.byte();
    if (status === STATUS.answered) return reader;
    const message = reader.str();
    if (status === STATUS.limited)
      throw new EmbeddedInadmissibleError("limitExceeded", { message });
    if (status === STATUS.invalid) throw new EmbeddedInvalidArgumentError(message);
    throw new EmbeddedInvariantError(message);
  }
}
