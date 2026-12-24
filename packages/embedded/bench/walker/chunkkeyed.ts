/**
 * The TypeScript half of the keyed values' parity (`bench/merge/src/merge/chunk/keyed.rs` is the
 * Rust half, the same harness): a deployment folding rows of keyed ops in commit order into a
 * directory of entry chunks, and writers that author every change as a whole-value write against
 * a head up to `stale` folds old. The oracle reads intents, never the core: a count is the sum of
 * every increment meant; a set member stands exactly when the last committed write that added or
 * removed it added it; a cell and a plain key hold the last committed value; the nested object
 * stands while a write reached it after the last committed write that dropped it. Every line
 * must match the Rust core's.
 */
import type { Value } from "convex/values";

import { Writer as Bytes } from "../../src/lib/writer";
import { commitTsPlaceholder } from "../../src/lib/commit";
import { Reader } from "../../src/lib/reader";
import type { Bound, Chunks, Next } from "../../src/sequence/chunk/fold";
import { Fold } from "../../src/sequence/chunk/fold";
import type { Inc } from "../../src/sequence/chunk/key";
import { type Edit, Edits } from "../../src/sequence/chunk/edits";
import { Keyeds } from "../../src/sequence/chunk/keyed";
import { KeyMaps } from "../../src/sequence/chunk/keymaps";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Author as Minter } from "../../src/sequence/chunk/author";
import { Correction } from "../../src/component/chunked/correction";
import { Router } from "../../src/sequence/chunk/router";
import { Directory } from "../../src/sequence/chunk/shelves";
import { Slots } from "../../src/sequence/chunk/slots";
import { decodeKey, encodeKey } from "../../src/sequence/key";
import type { Kind } from "../../src/sequence/schema";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Random, TIE } from "./chunk";
import { fnv, hex } from "./chunklists";

type Root = "object" | "count" | "set" | "cell";

const authored = (kind: Kind, slots: Slots[], value: Value): Op[] => {
  const router = new Router([]);
  const view = { router, maps: new KeyMaps(), chunks: [], ids: [], slots, values: [] };
  return new Correction(kind, Minter.device(1), TIE)
    .written({ view: () => view }, value, { next: 0 })
    .flatMap((each) => each.ops);
};

const kindOf = (root: Root): Kind => {
  switch (root) {
    case "object":
      return {
        kind: "map",
        fields: [
          [
            "meta",
            {
              kind: "map",
              fields: [
                ["labels", { kind: "set" }],
                ["votes", { kind: "count" }],
              ],
            },
          ],
          ["n", { kind: "count" }],
          ["tags", { kind: "set" }],
          ["title", { kind: "cell" }],
        ],
      };
    case "count":
      return { kind: "count" };
    case "set":
      return { kind: "set" };
    case "cell":
      return { kind: "cell" };
  }
};

interface Config {
  readonly root: Root;
  readonly writers: number;
  readonly rounds: number;
  readonly stale: number;
}

const CONFIGS: readonly Config[] = [
  { root: "object", writers: 10, rounds: 20, stale: 0 },
  { root: "object", writers: 10, rounds: 20, stale: 3 },
  { root: "object", writers: 100, rounds: 6, stale: 2 },
  { root: "count", writers: 10, rounds: 20, stale: 3 },
  { root: "count", writers: 100, rounds: 6, stale: 2 },
  { root: "set", writers: 10, rounds: 20, stale: 3 },
  { root: "set", writers: 100, rounds: 6, stale: 2 },
  { root: "cell", writers: 10, rounds: 20, stale: 3 },
  { root: "cell", writers: 100, rounds: 6, stale: 2 },
];

const SHARED = ["x", "y", "z"] as const;

/** The search's bound, small so its containers split and an unset strips across chunks. */
const SEARCHED: Bound = { bytes: 96, chars: 4096, runs: Fold.RUNS };

const ratio = (n: number, d: number): number => Math.round((n / Math.max(d, 1)) * 100) / 100;

const spelled = (value: Value): Uint8Array => {
  const out = new Bytes();
  out.value(value);
  return out.finish();
};

const same = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length === b.length && a.every((byte, at) => byte === b[at]);

const order = (a: Uint8Array, b: Uint8Array): number => {
  for (let at = 0; at < Math.min(a.length, b.length); at++)
    if (a[at] !== b[at]) return (a[at] ?? 0) - (b[at] ?? 0);
  return a.length - b.length;
};

const fields = (value: Value | undefined): Record<string, Value> | undefined =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer)
    ? Object.fromEntries(
        Object.entries(value).filter((entry): entry is [string, Value] => entry[1] !== undefined),
      )
    : undefined;

class Store implements Chunks {
  readonly slotted = new Map<Inc, Slots>();

  read(inc: Inc): never {
    throw new EmbeddedInvariantError(`chunk ${inc}`);
  }

  slots(number: Inc): Slots {
    const slots = this.slotted.get(number);
    if (slots === undefined) throw new EmbeddedInvariantError(`keyed chunk ${number}`);
    return slots.clone();
  }
}

/** A keyed container on the deployment. */
class Container {
  directory = Directory.empty(1);
  readonly store = new Store();
  readonly next: Next = { inc: 1 };
  version = 1;
  documents = 0;
  ops = 0;
  splits = 0;

  constructor(
    readonly kind: Kind,
    readonly bound: Bound,
  ) {
    this.store.slotted.set(1, new Slots(1, []));
  }

  fold(rows: readonly Row[]): void {
    const fold = new Fold(
      "keyed",
      new Router([]),
      new KeyMaps(),
      this.store,
      undefined,
      this.directory.clone(),
      this.kind,
    );
    for (const row of rows)
      for (const op of row.ops) {
        this.ops += 1;
        fold.step(op, [0]);
      }
    const folded = fold.finish(this.bound, this.next, this.version);
    this.documents += folded.documents;
    this.splits += folded.splits;
    for (const slots of folded.slots) this.store.slotted.set(slots.number, slots);
    this.directory = folded.directory;
    this.version += 1;
  }

  get chunks(): Slots[] {
    return this.directory.shelves.flatMap((shelf) => this.store.slotted.get(shelf.number) ?? []);
  }

  render(): Value {
    return new Keyeds(this.kind).render(this.chunks);
  }

  /** The head a writer reads: its value and a copy of the entry chunks it was rendered from,
   * which a write against it diffs. */
  head(): [Value, Slots[]] {
    const chunks = this.chunks.map(
      (chunk) =>
        new Slots(
          chunk.number,
          chunk.entries.map((slot) => ({ name: slot.name, value: slot.value })),
        ),
    );
    return [this.render(), chunks];
  }

  digest(hash: { value: number }): [number, number] {
    const out = new Bytes();
    this.directory.write(out);
    const directory = out.finish();
    hash.value = fnv(hash.value, directory);
    let chunks = 0;
    for (const slots of this.chunks) {
      const encoded = slots.encode();
      chunks += encoded.length;
      hash.value = fnv(hash.value, encoded);
    }
    return [chunks, directory.length];
  }

  reread(): void {
    for (const slots of this.chunks) {
      const bytes = slots.encode();
      if (!same(Slots.decode(bytes, slots.number).encode(), bytes))
        throw new EmbeddedInvariantError(`keyed chunk ${slots.number} read back apart`);
    }
    const out = new Bytes();
    this.directory.write(out);
    const bytes = out.finish();
    const reader = new Reader(bytes);
    const again = new Bytes();
    Directory.read(reader).write(again);
    reader.finish();
    if (!same(again.finish(), bytes))
      throw new EmbeddedInvariantError("the directory read back apart");
  }
}

/** What one write meant, as its author decided it: never read from the core. */
interface Intent {
  count: number;
  members: [string, boolean][];
  cell?: Value;
  a?: Value;
  b?: { readonly value: Value | undefined };
  dropped: boolean;
  votes?: number;
  labels?: [string, boolean][];
}

const intent = (): Intent => ({ count: 0, members: [], dropped: false });

class Expected {
  count = 0;
  readonly members = new Map<string, boolean>();
  cell: Value | undefined;
  a: Value | undefined;
  b: Value | undefined;
  meta: { votes: number | undefined; labels: Map<string, boolean> | undefined } | undefined;
  increments = 0;

  commit(meant: Intent): void {
    this.count += meant.count;
    if (meant.count !== 0) this.increments += 1;
    for (const [member, present] of meant.members) this.members.set(member, present);
    if (meant.cell !== undefined) this.cell = meant.cell;
    if (meant.a !== undefined) this.a = meant.a;
    if (meant.b !== undefined) this.b = meant.b.value;
    if (meant.dropped) this.meta = undefined;
    if (meant.votes !== undefined || meant.labels !== undefined) {
      this.meta ??= { votes: undefined, labels: undefined };
      if (meant.votes !== undefined) this.meta.votes = (this.meta.votes ?? 0) + meant.votes;
      if (meant.labels !== undefined) {
        const labels = (this.meta.labels ??= new Map());
        for (const [member, present] of meant.labels) labels.set(member, present);
      }
    }
  }

  static set(members: ReadonlyMap<string, boolean>): Value {
    return [...members]
      .filter(([, present]) => present)
      .map(([member]): [Uint8Array, Value] => [encodeKey(member), member])
      .sort((a, b) => order(a[0], b[0]))
      .map(([, value]) => value);
  }

  value(root: Root): Value {
    switch (root) {
      case "count":
        return this.count;
      case "set":
        return Expected.set(this.members);
      case "cell":
        return this.cell ?? null;
      case "object": {
        const object: Record<string, Value> = {};
        if (this.a !== undefined) object.a = this.a;
        if (this.b !== undefined) object.b = this.b;
        if (this.meta !== undefined) {
          const meta: Record<string, Value> = {};
          if (this.meta.labels !== undefined) meta.labels = Expected.set(this.meta.labels);
          if (this.meta.votes !== undefined) meta.votes = this.meta.votes;
          object.meta = meta;
        }
        object.n = this.count;
        object.tags = Expected.set(this.members);
        if (this.cell !== undefined) object.title = this.cell;
        return object;
      }
    }
  }
}

/** A writer's authoring: the run's counter of unique values. */
class Author {
  constructor(
    readonly random: Random,
    readonly fresh: { value: number },
  ) {}

  unique(): string {
    this.fresh.value += 1;
    return `u${this.fresh.value}`;
  }

  increment(): number {
    return this.random.below(9) - 3;
  }

  /** A set's members after a write over `view`'s: a shared one toggled, a unique one it saw
   * removed, a unique one added and a member written twice, each by chance. */
  members(view: Value | undefined, meant: [string, boolean][]): Value[] {
    const members: Value[] = Array.isArray(view) ? [...view] : [];
    if (this.random.next() < 0.3) {
      const shared = SHARED[this.random.below(SHARED.length)] ?? "x";
      const held = members.indexOf(shared);
      if (held >= 0) {
        members.splice(held, 1);
        meant.push([shared, false]);
      } else {
        members.push(shared);
        meant.push([shared, true]);
      }
    }
    const unique = members.flatMap((member, at) =>
      typeof member === "string" && (SHARED as readonly string[]).includes(member) ? [] : [at],
    );
    if (unique.length > 0 && this.random.next() < 0.3) {
      const at = unique[this.random.below(unique.length)] ?? 0;
      const [gone] = members.splice(at, 1);
      if (typeof gone === "string") meant.push([gone, false]);
    }
    if (this.random.next() < 0.6) {
      const member = this.unique();
      meant.push([member, true]);
      members.push(member);
    }
    if (members.length > 0 && this.random.next() < 0.2) {
      const twice = members[this.random.below(members.length)];
      if (twice !== undefined) members.push(twice);
    }
    return members;
  }

  static count(view: Value | undefined, by: number): number {
    return (typeof view === "number" ? view : 0) + by;
  }

  write(root: Root, view: Value): [Value, Intent] {
    const meant = intent();
    switch (root) {
      case "count":
        meant.count = this.increment();
        return [Author.count(view, meant.count), meant];
      case "set":
        return [this.members(view, meant.members), meant];
      case "cell": {
        const value = this.unique();
        meant.cell = value;
        return [value, meant];
      }
      case "object":
        return [this.object(view, meant), meant];
    }
  }

  object(view: Value, meant: Intent): Value {
    const object = fields(view) ?? {};
    meant.count = this.increment();
    object.n = Author.count(object.n, meant.count);
    object.tags = this.members(object.tags, meant.members);
    if (this.random.next() < 0.3) {
      const title = this.unique();
      meant.cell = title;
      object.title = title;
    }
    if (this.random.next() < 0.3) {
      this.fresh.value += 1;
      meant.a = this.fresh.value;
      object.a = this.fresh.value;
    }
    if (this.random.next() < 0.3) {
      if (object.b !== undefined) {
        delete object.b;
        meant.b = { value: undefined };
      } else {
        const b = this.unique();
        meant.b = { value: b };
        object.b = b;
      }
    }
    const held = object.meta;
    delete object.meta;
    if (held !== undefined && this.random.next() < 0.05) meant.dropped = true;
    else if (held !== undefined) {
      const meta = fields(held);
      if (meta === undefined) object.meta = held;
      else {
        if (this.random.next() < 0.5) {
          const by = this.increment();
          const fresh = meta.votes === undefined;
          meta.votes = Author.count(meta.votes, by);
          if (by !== 0 || fresh) meant.votes = by;
        }
        if (this.random.next() < 0.5) {
          const labels: [string, boolean][] = [];
          const fresh = meta.labels === undefined;
          meta.labels = this.members(meta.labels, labels);
          if (labels.length > 0 || fresh) meant.labels = labels;
        }
        object.meta = meta;
      }
    } else if (this.random.next() < 0.3) {
      const by = this.increment();
      meant.votes = by;
      const labels: [string, boolean][] = [];
      const members = this.members(undefined, labels);
      meant.labels = labels;
      object.meta = { votes: Author.count(undefined, by), labels: members };
    }
    return object;
  }
}

interface Run {
  readonly records: number;
  readonly increments: number;
  readonly container: Container;
  readonly fault: string | undefined;
}

const run = (config: Config, seed: number): Run => {
  const random = new Random((Math.imul(seed, 2654435761) ^ 0x6b657973) >>> 0);
  const fresh = { value: 0 };
  const container = new Container(kindOf(config.root), SEARCHED);
  const heads: [Value, Slots[]][] = [container.head()];
  const expected = new Expected();
  let records = 0;
  for (let round = 0; round < config.rounds; round++) {
    const written: [Row, Intent][] = [];
    for (let w = 0; w < config.writers; w++) {
      const lag = Math.min(random.below(config.stale + 1), heads.length - 1);
      const [view, slots] = heads[heads.length - 1 - lag] ?? [null, []];
      const [value, meant] = new Author(random, fresh).write(config.root, view);
      const row = new Row(authored(container.kind, slots, value));
      if (
        !same(
          Row.decode(row.encode(Row.OWN, TIE), Row.OWN, TIE).encode(Row.OWN, TIE),
          row.encode(Row.OWN, TIE),
        )
      )
        return {
          records,
          increments: expected.increments,
          container,
          fault: `round ${round}: a row read back apart`,
        };
      written.push([row, meant]);
    }
    const order = written.map((_, at) => at);
    for (let at = order.length - 1; at >= 1; at--) {
      const other = random.below(at + 1);
      [order[at], order[other]] = [order[other] ?? 0, order[at] ?? 0];
    }
    for (const at of order) {
      const each = written[at];
      if (each !== undefined) expected.commit(each[1]);
    }
    const rows = order.flatMap((at) => written[at]?.[0] ?? []);
    records += rows.length;
    container.fold(rows);
    container.reread();
    const head = container.render();
    if (!same(spelled(head), spelled(expected.value(config.root))))
      return {
        records,
        increments: expected.increments,
        container,
        fault: `round ${round}: the head is not the oracle's`,
      };
    heads.push(container.head());
  }
  return { records, increments: expected.increments, container, fault: undefined };
};

const search = (config: Config, seeds: number): Record<string, unknown> => {
  let failures = 0;
  let first: string | undefined;
  const hash = { value: 0x811c9dc5 };
  let [records, ops, documents, increments, splits, chunkBytes, directoryBytes] = [
    0, 0, 0, 0, 0, 0, 0,
  ];
  for (let seed = 0; seed < seeds; seed++) {
    let done: Run;
    try {
      done = run(config, seed);
    } catch {
      failures += 1;
      first ??= `seed ${seed}: the core refused`;
      continue;
    }
    if (done.fault !== undefined) {
      failures += 1;
      first ??= `seed ${seed}: ${done.fault}`;
    }
    records += done.records;
    increments += done.increments;
    ops += done.container.ops;
    documents += done.container.documents;
    splits += done.container.splits;
    const [chunks, directory] = done.container.digest(hash);
    chunkBytes += chunks;
    directoryBytes += directory;
  }
  return {
    keyed: config.root,
    writers: config.writers,
    rounds: config.rounds,
    stale: config.stale,
    control: "none",
    seeds,
    failures,
    records,
    ops,
    increments,
    docsAnOp: ratio(documents, ops),
    splits,
    chunkBytes,
    directoryBytes,
    digest: hex(hash.value),
    ...(first === undefined ? {} : { first }),
  };
};

const unhex = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (byte) => Number.parseInt(byte, 16));

const refuses = (run: () => void): boolean => {
  try {
    run();
    return false;
  } catch {
    return true;
  }
};

/** What a hostile or long-lived container must still answer, the Rust harness's line: a count's
 * difference read at the bound of 2^53 - 1 and past it (the bytes `hostile` in Rust spells), a
 * nested container's key reached and unset as a declared map's head while an assign of it is
 * refused (docs/spec/fields/kinds.yaml, Composed), and a count summed past 2^53 exact, as the
 * integer sum made a float once (docs/spec/fields/conflicts.yaml, Exact). */
const hostile = (): Record<string, unknown> => {
  const bound = 2 ** 53 - 1;
  const spelled = (difference: number): Uint8Array => {
    const out = new Bytes();
    Edits.encode(out, { kind: "count", difference });
    return out.finish();
  };
  const read = (bytes: Uint8Array): boolean => !refuses(() => Edits.decode(new Reader(bytes)));
  const past = "028080808080808020";
  const pastNegative = "02ffffffffffffff1f";
  const nested = new Container({ kind: "map", fields: [["t", { kind: "text" }]] }, SEARCHED);
  const edited = (edit: Edit): void =>
    nested.fold([new Row([{ kind: "keyed", path: ["t"], edit, spans: [] }])]);
  edited({ kind: "reach" });
  const encoded = (value: Value): Uint8Array => {
    const out = new Bytes();
    out.value(value);
    return out.finish();
  };
  const reached = same(encoded(nested.render()), encoded({ t: "" }));
  edited({ kind: "unset" });
  const unset = same(encoded(nested.render()), encoded({}));
  const refused = refuses(() => edited({ kind: "assign", value: "x" }));
  const count = new Container({ kind: "count" }, SEARCHED);
  const steps = [bound, bound, 2, 1, 1, 1];
  for (const difference of steps)
    count.fold([
      new Row([{ kind: "keyed", path: [], edit: { kind: "count", difference }, spans: [] }]),
    ]);
  const exact = steps.reduce((sum, difference) => sum + BigInt(difference), 0n);
  const held = count.render();
  const round = (value: Value): boolean => {
    const back = decodeKey(encodeKey(value));
    return back !== undefined && same(encoded(back), encoded(value));
  };
  const named = (fields: [string, Value][]): Value => {
    const out: Record<string, Value> = {};
    for (const [name, field] of fields)
      Object.defineProperty(out, name, {
        value: field,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    return out;
  };
  const emptyNameRound = [
    named([["", 1n]]),
    named([
      ["", named([["", null]])],
      ["a", 2n],
    ]),
    [named([["", null]]), 3n],
  ].every(round);
  const protoKept = round(named([["__proto__", 1n]]));
  const minimalRound = [
    -(2n ** 63n),
    -32_769n,
    -129n,
    -128n,
    -1n,
    1n,
    127n,
    128n,
    32_768n,
    2n ** 63n - 1n,
  ].every(round);
  const nonMinimalRefused = [
    [0x09, 0x80],
    [0x09, 0x00],
    [0x0a, 0x00, 0x05],
    [0x07, 0x7f],
    [0x0b, 0x00, 0x00, 0x00, 0x05],
  ].every((bytes) => decodeKey(new Uint8Array(bytes)) === undefined);
  const pendingRefused = [commitTsPlaceholder, named([["a", [commitTsPlaceholder]]])].every(
    (member) => refuses(() => authored({ kind: "set" }, [], [member])),
  );
  return {
    hostile: "keyed",
    boundRead: read(spelled(bound)),
    negativeBoundRead: read(spelled(-bound)),
    pastBoundRead: read(unhex(past)),
    pastNegativeBoundRead: read(unhex(pastNegative)),
    pastBoundBytes: [...unhex(past)],
    pastNegativeBoundBytes: [...unhex(pastNegative)],
    nestedReached: reached,
    nestedUnset: unset,
    nestedAssignRefused: refused,
    sumExact: held === Number(exact),
    sum: held,
    emptyNameRound,
    protoKept,
    minimalRound,
    nonMinimalRefused,
    pendingRefused,
  };
};

export class Keyed {
  /** Prints the hostile line; false when a hostile read, unset or sum answered wrong. */
  static hostile(this: void): boolean {
    const line = hostile();
    process.stdout.write(`${JSON.stringify(line)}\n`);
    return (
      line.boundRead === true &&
      line.negativeBoundRead === true &&
      line.pastBoundRead === false &&
      line.pastNegativeBoundRead === false &&
      line.nestedReached === true &&
      line.nestedUnset === true &&
      line.nestedAssignRefused === true &&
      line.sumExact === true &&
      line.emptyNameRound === true &&
      line.protoKept === true &&
      line.minimalRound === true &&
      line.nonMinimalRefused === true &&
      line.pendingRefused === true
    );
  }

  /** Prints a line a config; false when the search failed. */
  static run(this: void, seeds: number): boolean {
    let failed = 0;
    for (const config of CONFIGS) {
      const line = search(config, seeds);
      failed += Number(line.failures);
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
    return failed === 0;
  }
}
