import type { Value } from "convex/values";
/** {@link Hold} */
import encoded from "../../dist/wasm/sequence.js";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { unbase64 } from "../lib/base64";
import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import { refuse } from "../sequence/fits";
import type { Kind } from "../sequence/schema";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";
import type { Assigned, Born, Floor } from "../../../../docs/spec/fields/merge.yaml";
import type { Hold, Named, Paged } from "../../../../docs/spec/fields/log.yaml";
import type { Typed } from "../../../../docs/spec/principles.yaml";

const VERB = {
  correct: 8,
  assign: 13,
  write: 14,
  render: 15,
  laid: 16,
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

  /** {@link Paged} */
  static written(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("write", write);
  }

  /** {@link Diff} */
  static correct(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("correct", write);
  }

  /** {@link Named} */
  static rendered(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("render", write);
  }

  /** {@link Born} {@link Floor} */
  static laid(this: void, write: (out: Bytes) => void): Reader {
    return Engine.#stateless("laid", write);
  }

  /** {@link Assigned} */
  static assigned(this: void, kind: Kind, value: Value): Value {
    return Engine.#stateless("assign", (out) => {
      writeKind(out, kind);
      out.value(value);
    }).value();
  }

  static #stateless(
    verb: "correct" | "write" | "render" | "assign" | "laid",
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
