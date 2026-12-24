/** {@link Listed} */
import encoded from "../../dist/wasm/sequence.js";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { unbase64 } from "../lib/base64";
import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Kind } from "../sequence/schema";
import type { Listed } from "../../../../docs/spec/fields/log.yaml";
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

export class Engine {
  static #module: WebAssembly.Module | undefined;
  static #kept: Engine | undefined;

  readonly #memory: WebAssembly.Memory;
  readonly #room: (length: number) => unknown;
  readonly #answer: () => unknown;

  constructor() {
    Engine.#module ??= new WebAssembly.Module(unbase64(encoded));
    const module = Engine.#module;
    const { memory, room, call } = Engine.#untrapped(
      () => new WebAssembly.Instance(module),
    ).exports;
    if (
      !(memory instanceof WebAssembly.Memory) ||
      typeof room !== "function" ||
      typeof call !== "function"
    )
      throw new EmbeddedInvariantError("sequence: a module without its exports");
    this.#memory = memory;
    this.#room = (length) => room(length);
    this.#answer = () => call();
  }

  /** {@link Listed} */
  static chunked(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("chunks", write);
  }

  /** {@link Listed} */
  static correct(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("correct", write);
  }

  static #stateless(verb: "correct" | "chunks", write: (out: Bytes) => void): Reader {
    const engine = Engine.#kept ?? new Engine();
    Engine.#kept = undefined;
    const answered = engine.call(verb, write);
    Engine.#kept = engine;
    return answered;
  }

  /** {@link Typed} */
  static #untrapped<T>(this: void, step: () => T): T {
    try {
      return step();
    } catch (error) {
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
    });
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
