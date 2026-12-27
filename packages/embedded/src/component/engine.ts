/** {@link Hold} */
import type { Value } from "convex/values";

import encoded from "../../dist/wasm/sequence.js";
import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { unbase64 } from "../lib/base64";
import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Rank } from "../sequence/chunk/rank";
import type { Tie } from "../sequence/chunk/tie";
import { refuse } from "../sequence/fits";
import type { Kind } from "../sequence/schema";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";
import type { Assigned, Born, Floor } from "../../../../docs/spec/fields/merge.yaml";
import type { Hold, Named, Paged } from "../../../../docs/spec/fields/log.yaml";
import type { Typed } from "../../../../docs/spec/principles.yaml";

/** docs/spec/fields/kinds.yaml, Composed */
export type Address = readonly string[];

/** docs/spec/fields/log.yaml, Parted */
export const DOC = {
  router: 0,
  shelves: 1,
  chunk: 4,
  ids: 5,
  slots: 6,
  values: 7,
  map: 8,
  born: 9,
  under: 10,
  head: 13,
} as const;

export interface DocRef {
  readonly address: Address;
  readonly tag: number;
  readonly number?: number | undefined;
}

export interface Doc {
  readonly ref: DocRef;
  readonly bytes: Uint8Array;
}

export interface Lent {
  readonly ref: DocRef;
  readonly bytes: Uint8Array | null;
}

export interface Handed {
  readonly mapsAbsent: boolean;
  readonly docs: readonly Lent[];
}

export interface Row {
  readonly address: string[];
  readonly row: Uint8Array;
}

/** {@link Named}, {@link Floor} */
export interface Shaped {
  readonly kind: Kind;
  readonly named: string | undefined;
  readonly floor: number;
}

export interface Bound {
  readonly bytes: number;
  readonly chars: number;
  readonly runs: number;
}

/** docs/spec/fields/log.yaml, Bounded; docs/spec/sync/peers.yaml, Indexed */
export type Judge = "none" | "bytes" | "held" | "admit" | "adopt" | "born";

export interface Submitted {
  readonly edits: readonly Row[];
  readonly own: number;
  readonly tie: Tie;
  readonly rank?: Rank | undefined;
  readonly judge: Judge;
  readonly limit?: number | undefined;
}

export type Refusal =
  | { readonly kind: "held" | "over" | "crowded" | "unnamed" | "collided" }
  | {
      readonly kind: "untied";
      readonly index: number;
      readonly spelled: bigint;
      readonly held: bigint;
    }
  | { readonly kind: "foreign"; readonly said: string };

export interface Write extends Shaped {
  readonly bytes: number;
  readonly bound: Bound;
  readonly finish: { readonly version: number; readonly next: number } | undefined;
  readonly opened: { readonly value: Value } | undefined;
  readonly work: Uint8Array | undefined;
  readonly records: readonly Submitted[];
  readonly ties: ReadonlyMap<number, Tie | undefined>;
  readonly handed: Handed;
}

export interface Ran {
  readonly refused: Refusal | undefined;
  readonly bytes: number;
  readonly whole: boolean;
  readonly floored: boolean;
  readonly landed: boolean;
  readonly rows: readonly Row[];
}

export interface Gone {
  readonly address: Address;
  readonly docs: readonly DocRef[];
}

export interface Written {
  /** {@link Parted} */
  readonly headed: number | undefined;
  readonly records: readonly Ran[];
  readonly next: number;
  readonly held: readonly Doc[];
  readonly put: readonly DocRef[];
  readonly out: readonly DocRef[];
  readonly listed: readonly (readonly [Address, boolean])[];
  readonly gone: readonly Gone[];
  readonly first: number | undefined;
  readonly entries: readonly (readonly [inc: number, chars: number])[];
  readonly rendered: { readonly value: Value } | undefined;
  readonly work: Uint8Array;
}

/** {@link Diff} {@link Born} */
export interface Correct extends Shaped {
  readonly author: { readonly deployment: boolean; readonly own: number };
  readonly tie: Tie;
  readonly counter: number;
  /** docs/spec/fields/merge.yaml, Born */
  readonly born: boolean;
  readonly written: Value;
  readonly shown: readonly Value[] | undefined;
  readonly handed: Handed;
}

export interface Corrected {
  readonly counter: number;
  readonly rows: readonly Row[];
}

export type Mode =
  | { readonly kind: "whole" }
  | { readonly kind: "spliced"; readonly opened: Value }
  | {
      readonly kind: "shown";
      readonly opened: Value;
      readonly whole: boolean;
      readonly raw: boolean;
    };

export interface Original {
  readonly address: Address;
  readonly inc: number;
  /** {@link Named} */
  readonly bytes: Uint8Array | undefined;
}

export interface Render extends Shaped {
  readonly mode: Mode;
  readonly originals: readonly Original[];
  readonly handed: Handed;
}

export interface Lay {
  readonly kind: Kind;
  readonly value: Value;
  readonly floor: number;
  readonly bound: Bound;
}

export interface Laid {
  readonly held: readonly Doc[];
  readonly next: number;
  readonly seeded: Value;
}

export interface List extends Shaped {
  readonly since: number;
  readonly only: readonly Address[] | undefined;
  readonly work: Uint8Array | undefined;
  readonly handed: Handed;
}

export interface Contained {
  readonly address: Address;
  readonly state: readonly Doc[];
  readonly docs: readonly Doc[];
  readonly routed: readonly number[];
}

export interface Rows {
  readonly kind: Kind;
  readonly own: number;
  readonly tie: Tie;
  readonly rows: readonly Row[];
}

/** docs/spec/fields/log.yaml, Faithful */
export type Claim =
  | { readonly kind: "text" | "item"; readonly value: Value }
  | { readonly kind: "key" | "element" | "mark"; readonly key: string; readonly value: Value }
  | { readonly kind: "gone"; readonly at: readonly string[]; readonly element?: Value };

/** docs/spec/fields/log.yaml, Faithful */
export interface Counted {
  readonly at: readonly string[];
  readonly difference: number;
  readonly put?: Value;
}

export interface Described {
  readonly commands: number;
  readonly any: boolean;
  readonly targets: readonly string[];
  readonly claims: readonly Claim[];
  readonly counted: readonly Counted[];
  readonly ordered: readonly Row[];
  readonly undone: readonly Row[] | undefined;
}

export type Effect<T> =
  | { readonly kind: "moved"; readonly value: T }
  | { readonly kind: "lacked"; readonly docs: readonly DocRef[] }
  | { readonly kind: "unread"; readonly writers: readonly number[] }
  | { readonly kind: "unnamed" };

const VERB = {
  correct: 8,
  assign: 13,
  write: 14,
  render: 15,
  laid: 16,
  listed: 17,
  rows: 18,
} as const;

const STATUS = { answered: 0, invariant: 1, limited: 2, invalid: 3 } as const;

const OUTCOME = { moved: 0, lacked: 1, unnamed: 2, unread: 3 } as const;

const KIND = {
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

const JUDGE = { none: 0, bytes: 1, held: 2, admit: 3, adopt: 4, born: 5 } as const;

const MODE = { whole: 0, spliced: 1, shown: 2 } as const;

const REFUSED = [
  undefined,
  "held",
  "over",
  "untied",
  "crowded",
  "unnamed",
  "collided",
  "foreign",
] as const;

const CLAIM = ["text", "item", "key", "element", "mark", "gone"] as const;

const NUMBERED: ReadonlySet<number> = new Set([DOC.chunk, DOC.ids, DOC.slots, DOC.values, DOC.map]);

const writeKind = (out: Bytes, kind: Kind): void => {
  out.byte(KIND[kind.kind]);
  if (kind.kind === "list" || kind.kind === "tree") writeKind(out, kind.item);
  if (kind.kind !== "map") return;
  writeEach(out, kind.fields, ([name, field]) => {
    out.str(name);
    writeKind(out, field);
  });
};

const writeEach = <T>(out: Bytes, items: readonly T[], write: (item: T) => void): void => {
  out.count(items.length);
  for (const item of items) write(item);
};

const writeOption = <T>(out: Bytes, held: T | undefined, write: (held: T) => void): void => {
  out.bool(held !== undefined);
  if (held !== undefined) write(held);
};

const readOption = <T>(reader: Reader, read: () => T): T | undefined =>
  reader.bool() ? read() : undefined;

const writeAddress = (out: Bytes, address: Address): void =>
  writeEach(out, address, (key) => out.str(key));

const readAddress = (reader: Reader): string[] => reader.list(() => reader.str());

const writeRef = (out: Bytes, { address, tag, number }: DocRef): void => {
  writeAddress(out, address);
  out.byte(tag);
  if (number !== undefined) out.u32(number);
};

const readId = (reader: Reader, address: Address): DocRef => {
  const tag = reader.byte();
  return { address, tag, number: NUMBERED.has(tag) ? reader.u32() : undefined };
};

const readRef = (reader: Reader): DocRef => readId(reader, readAddress(reader));

const readDoc = (reader: Reader, ref: DocRef): Doc => ({ ref, bytes: reader.bytes() });

const writeHanded = (out: Bytes, { mapsAbsent, docs }: Handed): void => {
  out.bool(mapsAbsent);
  writeEach(out, docs, ({ ref, bytes }) => {
    writeRef(out, ref);
    writeOption(out, bytes ?? undefined, (held) => out.bytes(held));
  });
};

const writeRows = (out: Bytes, rows: readonly Row[]): void =>
  writeEach(out, rows, ({ address, row }) => {
    writeAddress(out, address);
    out.bytes(row);
  });

const readRows = (reader: Reader): Row[] =>
  reader.list(() => ({ address: readAddress(reader), row: reader.bytes() }));

const writeTie = (out: Bytes, tie: Tie): void => out.u64((BigInt(tie.hi) << 32n) | BigInt(tie.lo));

const writeShaped = (out: Bytes, { kind, named, floor }: Shaped): void => {
  writeKind(out, kind);
  writeOption(out, named, (text) => out.str(text));
  out.u32(floor);
};

const writeBound = (out: Bytes, { bytes, chars, runs }: Bound): void => {
  out.u32(bytes);
  out.u32(chars);
  out.u32(runs);
};

const readRefusal = (reader: Reader): Refusal | undefined => {
  const kind = REFUSED[reader.byte()];
  if (kind === "untied")
    return { kind, index: reader.u32(), spelled: reader.u64(), held: reader.u64() };
  if (kind === "foreign") return { kind, said: reader.str() };
  return kind === undefined ? undefined : { kind };
};

const readWritten = (reader: Reader): Written => ({
  headed: readOption(reader, () => reader.u32()),
  records: reader.list(() => ({
    refused: readRefusal(reader),
    bytes: reader.i64(),
    whole: reader.bool(),
    floored: reader.bool(),
    landed: reader.bool(),
    rows: readRows(reader),
  })),
  next: reader.u32(),
  held: reader.list(() => readDoc(reader, readRef(reader))),
  put: reader.list(() => readRef(reader)),
  out: reader.list(() => readRef(reader)),
  listed: reader.list(() => [readAddress(reader), reader.bool()] as const),
  gone: reader.list(() => {
    const address = readAddress(reader);
    return { address, docs: reader.list(() => readId(reader, address)) };
  }),
  first: readOption(reader, () => reader.u32()),
  entries: reader.list(() => [reader.u32(), reader.u32()] as const),
  rendered: readOption(reader, () => ({ value: reader.value() })),
  work: reader.bytes(),
});

const readContained = (reader: Reader): Contained => {
  const address = readAddress(reader);
  const docs = (): Doc[] => reader.list(() => readDoc(reader, readId(reader, address)));
  return { address, state: docs(), docs: docs(), routed: reader.list(() => reader.u32()) };
};

const readClaim = (reader: Reader): Claim => {
  const kind = CLAIM[reader.byte()];
  switch (kind) {
    case "text":
    case "item":
      return { kind, value: reader.value() };
    case "key":
    case "element":
    case "mark":
      return { kind, key: reader.str(), value: reader.value() };
    case "gone": {
      const at = readAddress(reader);
      const element = readOption(reader, () => ({ value: reader.value() }));
      return element === undefined ? { kind, at } : { kind, at, element: element.value };
    }
    case undefined:
      return reader.refuse("a claim's kind");
  }
};

const readCounted = (reader: Reader): Counted => {
  const at = readAddress(reader);
  const difference = reader.f64();
  const put = readOption(reader, () => ({ value: reader.value() }));
  return put === undefined ? { at, difference } : { at, difference, put: put.value };
};

/** {@link Typed} */
const untrapped = <T>(step: () => T, full?: () => unknown): T => {
  try {
    return step();
  } catch (error) {
    if (full?.() === 1) refuse("sequence: the call is past the engine's memory");
    throw new EmbeddedInvariantError(`sequence: the engine trapped: ${String(error)}`);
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
    const { memory, room, call, full } = untrapped(() => new WebAssembly.Instance(module)).exports;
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
  static write(this: void, input: Write): Effect<Written> {
    const answer = Engine.#stateless("write", (out) => {
      writeShaped(out, input);
      out.i64(input.bytes);
      writeBound(out, input.bound);
      writeOption(out, input.finish, ({ version, next }) => {
        out.u32(version);
        out.u32(next);
      });
      writeOption(out, input.opened, ({ value }) => out.value(value));
      writeOption(out, input.work, (work) => out.bytes(work));
      writeEach(out, input.records, ({ own, tie, rank, judge, limit, edits }) => {
        out.u32(own);
        writeTie(out, tie);
        writeOption(out, rank, (held) => held.write(out));
        out.byte(JUDGE[judge]);
        writeOption(out, limit, (bytes) => out.i64(bytes));
        writeRows(out, edits);
      });
      writeEach(out, [...input.ties], ([index, tie]) => {
        out.u32(index);
        writeOption(out, tie, (held) => writeTie(out, held));
      });
      writeHanded(out, input.handed);
    });
    return Engine.#effect(answer, readWritten);
  }

  /** {@link Diff} */
  static correct(this: void, input: Correct): Effect<Corrected> {
    const answer = Engine.#stateless("correct", (out) => {
      writeShaped(out, input);
      out.bool(input.author.deployment);
      out.u32(input.author.own);
      writeTie(out, input.tie);
      out.u64(BigInt(input.counter));
      out.bool(input.born);
      out.byte(input.shown === undefined ? 0 : 1);
      out.value(input.written);
      if (input.shown !== undefined) writeEach(out, input.shown, (value) => out.value(value));
      writeHanded(out, input.handed);
    });
    return Engine.#effect(answer, (reader) => ({
      counter: Number(reader.u64()),
      rows: readRows(reader),
    }));
  }

  /** {@link Named} */
  static render(this: void, input: Render): Effect<Value[]> {
    const { mode } = input;
    const answer = Engine.#stateless("render", (out) => {
      writeShaped(out, input);
      out.byte(MODE[mode.kind]);
      if (mode.kind !== "whole") out.value(mode.opened);
      if (mode.kind === "shown") {
        out.bool(mode.whole);
        out.bool(mode.raw);
      }
      writeEach(out, input.originals, ({ address, inc, bytes }) => {
        writeAddress(out, address);
        out.u32(inc);
        writeOption(out, bytes, (stored) => out.bytes(stored));
      });
      writeHanded(out, input.handed);
    });
    return Engine.#effect(answer, (reader) =>
      mode.kind === "shown" ? reader.list(() => reader.value()) : [reader.value()],
    );
  }

  /** {@link Born} {@link Floor} */
  static laid(this: void, { kind, value, floor, bound }: Lay): Laid {
    const reader = Engine.#stateless("laid", (out) => {
      writeKind(out, kind);
      out.value(value);
      out.u32(floor);
      writeBound(out, bound);
    });
    return {
      held: reader.list(() => readDoc(reader, readRef(reader))),
      next: reader.u32(),
      seeded: reader.value(),
    };
  }

  /** {@link Named} */
  static listed(this: void, input: List): Effect<Contained[]> {
    const answer = Engine.#stateless("listed", (out) => {
      writeShaped(out, input);
      out.i64(input.since);
      out.byte(input.only === undefined ? 0 : 1);
      if (input.only !== undefined)
        writeEach(out, input.only, (address) => writeAddress(out, address));
      writeOption(out, input.work, (work) => out.bytes(work));
      writeHanded(out, input.handed);
    });
    return Engine.#effect(answer, (reader) => reader.list(() => readContained(reader)));
  }

  /** docs/spec/fields/log.yaml, Faithful */
  static rows(this: void, { kind, own, tie, rows }: Rows): Described {
    const reader = Engine.#stateless("rows", (out) => {
      writeKind(out, kind);
      out.u32(own);
      writeTie(out, tie);
      writeRows(out, rows);
    });
    return {
      commands: reader.u32(),
      any: reader.bool(),
      targets: reader.list(() => reader.str()),
      claims: reader.list(() => readClaim(reader)),
      counted: reader.list(() => readCounted(reader)),
      ordered: readRows(reader),
      undone: readOption(reader, () => readRows(reader)),
    };
  }

  /** {@link Assigned} */
  static assigned(this: void, kind: Kind, value: Value): Value {
    return Engine.#stateless("assign", (out) => {
      writeKind(out, kind);
      out.value(value);
    }).value();
  }

  static #effect<T>(this: void, reader: Reader, moved: (reader: Reader) => T): Effect<T> {
    switch (reader.byte()) {
      case OUTCOME.moved:
        return { kind: "moved", value: moved(reader) };
      case OUTCOME.lacked:
        return { kind: "lacked", docs: reader.list(() => readRef(reader)) };
      case OUTCOME.unnamed:
        return { kind: "unnamed" };
      case OUTCOME.unread:
        return { kind: "unread", writers: reader.list(() => reader.u32()) };
      default:
        return reader.refuse("an engine's outcome");
    }
  }

  static #stateless(verb: keyof typeof VERB, write: (out: Bytes) => void): Reader {
    const engine = Engine.#kept ?? new Engine();
    Engine.#kept = undefined;
    const answered = engine.call(verb, write);
    Engine.#kept = engine;
    return answered;
  }

  call(verb: keyof typeof VERB, write: (out: Bytes) => void): Reader {
    const input = Bytes.encode((out) => {
      out.byte(VERB[verb]);
      write(out);
    });
    const from = untrapped(() => {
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
