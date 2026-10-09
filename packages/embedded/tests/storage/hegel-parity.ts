import * as hegel from "@hegeldev/hegel";
import { isDeepStrictEqual } from "node:util";
import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { Lookup } from "../../src/component/merge/lookup";
import { Order } from "../../src/component/merge/order";
import { View } from "../../src/component/merge/view";
import { type Causal, State, scalarKey } from "../../src/merge/state";
import { scalar } from "../../src/merge/frame";
import { encodeValue, type MergeValue } from "../../src/merge/value";
import { FieldEngine, rootKind } from "../../src/component/merge/engine";
import { record } from "../../src/lib/record";
import { Frame, ROOT, Update } from "../../src/merge/frame";
import { compareBytes, hex, unhex } from "../../src/merge/identity";
import { Refusal } from "../../src/merge/refusal";
import { delivery, settings, type Kind } from "../testkit/merge/history";
import * as gs from "@hegeldev/hegel/generators";
import { nativeModule } from "../testkit/native";
import { type Placed, placement } from "../testkit/merge/placement";
import type { Context } from "../../src/merge/clock";

/**
 * Any drawn history of any field kind, authored once in Rust, with drawn bytes overwritten or cut,
 * and delivered in a drawn order: the TypeScript component engine and the Rust engine read the
 * same bytes to the same observation of every container and the same per-frame verdict or refusal
 * code, decoder refusals included, and the TypeScript encoder spells every frame either decoder
 * accepts byte for byte. Doc fields reach all seven container kinds nested under their root map.
 */

type Apply = (kind: string, frames: string[]) => string;
type Author = (kind: string, steps: string) => (string | null)[];
type Result = { readonly observed: unknown; readonly verdicts: readonly string[] };

/** Bigints spelled as decimal strings, so both engines' JSON compares by value. */
const plain = (value: unknown): unknown =>
  JSON.parse(
    JSON.stringify(value, (_, each: unknown) => (typeof each === "bigint" ? `${each}` : each)),
  );

const typescript = (kind: Kind, frames: readonly Uint8Array[]): Result => {
  const engine = new FieldEngine();
  const judged = frames.map((frame): { refused: string } | { id: string } => {
    let decoded: Frame;
    try {
      decoded = Frame.decode(frame);
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
      return { refused: error.code };
    }
    const encoded = new Frame(
      {
        groupId: decoded.groupId,
        authorContextRoot: unhex(decoded.root),
        lineage: decoded.lineage,
        witness: decoded.witness,
      },
      decoded.operations,
    ).bytes;
    if (hex(encoded) !== hex(frame)) {
      throw new Error(`the TypeScript encoder spells ${hex(frame)} as ${hex(encoded)}`);
    }
    try {
      engine.import(frame.slice().buffer, kind);
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
      return { refused: error.code };
    }
    return { id: decoded.group.id };
  });
  const verdicts = judged.map((each) =>
    "refused" in each
      ? each.refused
      : (engine.refusal(each.id) ??
        (engine.held(each.id)?.withheld === false ? "applied" : "withheld")),
  );
  return { observed: plain(engine.materialized(kind).table), verdicts };
};

/** Whether the TypeScript decoder reads `frame`. */
const decodes = (frame: Uint8Array): boolean => {
  try {
    Frame.decode(frame);
    return true;
  } catch {
    return false;
  }
};

/** A drawn fault in one frame: a byte overwritten, or the frame cut short. */
const damaged = (tc: hegel.TestCase, frames: readonly Uint8Array[]): Uint8Array[] => {
  const faults = tc.draw(
    gs.arrays(
      gs.tuples(
        gs.integers({ minValue: 0, maxValue: 255 }),
        gs.integers({ minValue: 0, maxValue: 65_535 }),
        gs.integers({ minValue: 0, maxValue: 255 }),
        gs.booleans(),
      ),
      { maxSize: 2 },
    ),
  );
  const out = frames.map((frame) => frame.slice());
  if (out.length === 0) return out;
  for (const [which, at, byte, cut] of faults) {
    const index = which % out.length;
    const frame = out[index]!;
    if (cut) out[index] = frame.slice(0, at % frame.length);
    else frame[at % frame.length] = byte;
  }
  return out;
};

/** Where a frame's field lineage key starts in its prelude. */
const LINEAGE_AT = 60;

/**
 * The frames with, on a drawn one, a copy claiming its group id in another field delivered just
 * before it. A refusal claims no identity, so the genuine frame is judged on its own bytes.
 */
const forgedAhead = (tc: hegel.TestCase, frames: readonly Uint8Array[]): Uint8Array[] => {
  const at = tc.draw(gs.integers({ minValue: -1, maxValue: frames.length - 1 }));
  const frame = frames[at];
  if (frame === undefined || frame.length < LINEAGE_AT + 32) return [...frames];
  const copy = frame.slice();
  copy[LINEAGE_AT] = (copy[LINEAGE_AT] ?? 0) ^ 1;
  return [...frames.slice(0, at), copy, ...frames.slice(at)];
};

const rust = (apply: Apply, kind: Kind, frames: readonly Uint8Array[]): Result => {
  const { observed, verdicts } = JSON.parse(
    apply(
      kind,
      frames.map((frame) => hex(frame)),
    ),
  ) as { observed: unknown; verdicts: string[] };
  return { observed: plain(observed), verdicts };
};

test("TypeScript and Rust engines agree on any history of any field kind", () => {
  const apply = (nativeModule() as unknown as { testkitMergeApply?: Apply }).testkitMergeApply;
  if (apply === undefined) throw new Error("build the native artifact with testkit");
  let cases = 0;
  hegel.test((tc) => {
    cases += 1;
    const { kind, frames: authored } = delivery(tc);
    const frames = damaged(tc, authored);
    // A fault the decoder admits is a forgery, which the ingest verdict property draws on purpose;
    // here each fault must be one both decoders see.
    if (frames.some((frame, index) => hex(frame) !== hex(authored[index]!) && decodes(frame)))
      return;
    const delivered = forgedAhead(tc, frames);
    const left = typescript(kind, delivered);
    const right = rust(apply, kind, delivered);
    if (!isDeepStrictEqual(left, right)) {
      throw new Error(
        `engines diverge on ${kind}\nts:   ${JSON.stringify(left)}\nrust: ${JSON.stringify(right)}`,
      );
    }
  }, settings(150));
  expect(cases).toBeGreaterThan(0);
}, 600_000);

const native = (): { apply: Apply; author: Author } => {
  const { testkitMergeApply: apply, testkitMergeAuthor: author } = nativeModule() as unknown as {
    testkitMergeApply?: Apply;
    testkitMergeAuthor?: Author;
  };
  if (apply === undefined || author === undefined) {
    throw new Error("build the native artifact with testkit");
  }
  return { apply, author };
};

/** One history the parity property shrank to, delivered to both engines as drawn. */
const example = (kind: Kind, frames: readonly Uint8Array[]) => {
  const apply = (nativeModule() as unknown as { testkitMergeApply?: Apply }).testkitMergeApply;
  if (apply === undefined) throw new Error("build the native artifact with testkit");
  const left = typescript(kind, frames);
  expect(rust(apply, kind, frames)).toEqual(left);
  return left.verdicts;
};

test("a refused forgery of a group id claims no identity in either engine", () => {
  const author = (nativeModule() as unknown as { testkitMergeAuthor: Author }).testkitMergeAuthor;
  const [frame] = author("doc", JSON.stringify([[0, 0, [[0, 0, 0, 0, 0]]]]));
  if (frame === null || frame === undefined) throw new Error("the step authors a group");
  const genuine = unhex(frame);
  const forged = genuine.slice();
  forged[LINEAGE_AT] = (forged[LINEAGE_AT] ?? 0) ^ 1;
  expect(example("doc", [forged, genuine])).toEqual(["foreignField", "applied"]);
});

test("an empty update is truncated before its first frame", () => {
  const code = (run: () => unknown) => {
    try {
      run();
    } catch (error) {
      if (error instanceof Refusal) return error.code;
      throw error;
    }
    return "admitted";
  };
  expect(code(() => Update.decode(new Uint8Array(0)))).toBe("truncated");
  expect(code(() => new FieldEngine().import(new ArrayBuffer(0), "doc"))).toBe("truncated");
});

/** One arena tree's pages in memory. */
class Pages {
  readonly #pages = new Map<string, ArrayBuffer>();

  readonly read: TreeRead = async (ranges) =>
    new Map(
      [...this.#pages].filter(([position]) =>
        ranges.some(([first, last]) => position >= first && position <= last),
      ),
    );

  write(written: ReadonlyMap<string, Uint8Array>, removed: readonly string[] = []) {
    for (const position of removed) this.#pages.delete(position);
    for (const [position, bytes] of written) this.#pages.set(position, bytes.slice().buffer);
  }
}

/** An arena values tree and its order pages folded slice by slice into in-memory page tables. */
class Index {
  readonly #values = new Pages();
  readonly #order = new Pages();
  root = Tree.empty;
  readonly #contexts = new Map<string, Context>();
  /** The groups folded so far, which the next slice's are placed after. */
  #folded = 0;

  get read(): TreeRead {
    return this.#values.read;
  }

  /** Fold one slice; `false` when the index does not keep it. */
  async fold(slice: readonly Placed[]): Promise<boolean> {
    for (const { frame, context } of slice) this.#contexts.set(frame.root, context);
    const next = await Arena.values(
      this.root,
      slice,
      { values: this.#values.read, order: this.#order.read },
      this.#folded,
    );
    if (next === undefined) return false;
    this.#folded += slice.length;
    this.#values.write(next.update.written, next.update.removed);
    this.#order.write(next.order);
    this.root = next.update.root;
    return true;
  }

  /**
   * Every sequence and text container's rendered items as the index's order reads them, beside
   * what `State` walks from the same frames, for the containers the frames hold, and every active
   * text's rendered text beside what `State` materializes.
   */
  async ordered(kind: Kind, frames: readonly Frame[]) {
    const state = new State(
      {
        containers: [{ id: ROOT, kind: rootKind(kind) }],
        groups: frames.map(({ group }) => group),
      },
      placed(placement(frames)),
    );
    const containers = new Map<string, "sequenceRange" | "textRange">();
    for (const { group } of frames) {
      for (const operation of group.operations) {
        if (operation.type.startsWith("sequence") && "containerId" in operation)
          containers.set(operation.containerId, "sequenceRange");
        if (operation.type.startsWith("text") && "containerId" in operation)
          containers.set(operation.containerId, "textRange");
      }
    }
    const index = this.order;
    const materialized = state.materialize(frames.map(({ group }) => group.id));
    const out: { container: string; index: unknown; state: unknown }[] = [];
    for (const [container, range] of containers) {
      const observed = materialized.table[container];
      if (range === "sequenceRange" && observed?.kind === "sequence") {
        const length = await index.length(container);
        out.push({
          container,
          index: (await index.elements(container, 0, length)).map(({ element }) => element),
          state: observed.elements.map(({ id }) => id),
        });
      }
      // An active text's rendered text and scalars, whole and in a window, as the projection
      // reads them.
      const text = materialized.text(container);
      if (text === undefined) continue;
      const length = await index.length(container);
      const scalars = Array.from(text.text);
      const [from, count] = [Math.floor(length / 3), Math.ceil(length / 3)];
      out.push({
        container,
        index: {
          length,
          text: await index.text(container, 0, length),
          scalars: await index.scalars(container, 0, length),
          window: await index.text(container, from, count),
        },
        state: {
          length: text.scalars.length,
          text: text.text,
          scalars: text.scalars,
          window: scalars.slice(from, from + count).join(""),
        },
      });
    }
    return out;
  }

  /** Every container the field reaches, as a hosted read takes it from this index alone. */
  async viewed(kind: Kind): Promise<unknown> {
    return plain(await new View(this.root, this.read, this.#order.read).table(rootKind(kind)));
  }

  /** The order the index publishes at its root. */
  get order(): Order {
    return new Order(new Lookup(this.root, this.#values.read), this.#order.read);
  }
}

/** What the engine materializes from `frames`. */
const materialized = (kind: Kind, frames: readonly Frame[]): unknown => {
  const engine = new FieldEngine();
  for (const frame of frames) engine.import(frame.bytes.slice().buffer, kind);
  return plain(engine.materialized(kind).table);
};

/**
 * The values index read at every cut a fold lands on, for the order and cadence drawn: each cut
 * reads as the engine materializes the groups it folded, and the last publishes the root one pass
 * over the whole history (a rebuild) does. `undefined` for a history the index does not keep.
 */
const certify = async (
  kind: Kind,
  order: readonly Placed[],
  cuts: readonly number[],
): Promise<{ checked: number; ordered: number } | undefined> => {
  const index = new Index();
  let at = 0;
  let checked = 0;
  let ordered = 0;
  for (const cut of [...cuts.filter((each) => each > 0 && each < order.length), order.length]) {
    if (cut <= at) continue;
    expect(await index.fold(order.slice(at, cut)), `the index keeps cut ${cut}`).toBe(true);
    at = cut;
    const folded = order.slice(0, at).map(({ frame }) => frame);
    expect(await index.viewed(kind), `cut ${at} viewed`).toEqual(materialized(kind, folded));
    for (const { container, index: read, state } of await index.ordered(kind, folded)) {
      expect(read, `cut ${at} order of ${container}`).toEqual(state);
      ordered += 1;
    }
    checked += 1;
  }
  const rebuilt = new Index();
  if (!(await rebuilt.fold(order))) throw new Error("a rebuild refused what the folds kept");
  expect(rebuilt.root).toBe(index.root);
  return { checked, ordered };
};

/** The container kinds a table renders something for. */
const rendered = (table: unknown): string[] =>
  Object.values(record(table) ?? {}).flatMap((each) => {
    const observation = record(each);
    const kind = observation?.kind;
    if (typeof kind !== "string") return [];
    const empty = Object.entries(observation ?? {}).every(
      ([key, value]) =>
        key === "kind" ||
        (Array.isArray(value) && value.length === 0) ||
        value === "" ||
        value === "0" ||
        value === false,
    );
    return empty ? [] : [kind];
  });

/**
 * The values index reads any drawn history of any field kind as the engine materializes it, at
 * every cut of a drawn fold cadence over a drawn delivery order, and a rebuild publishes the root
 * the folds did. Every one of the seven container kinds is reached.
 */
test("the values index reads every kind as the engine does at every fold cut", async () => {
  const reached = new Map<string, number>();
  let compared = 0;
  let ordered = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc, true);
    const order = placement(raw.map((frame) => Frame.decode(frame)));
    const cuts = tc.draw(
      gs.arrays(gs.integers({ minValue: 0, maxValue: Math.max(0, order.length) }), {
        maxSize: 4,
      }),
    );
    const checked = await certify(
      kind,
      order,
      cuts.toSorted((left, right) => left - right),
    );
    if (checked === undefined) return;
    compared += checked.checked;
    ordered += checked.ordered;
    for (const each of rendered(
      materialized(
        kind,
        order.map(({ frame }) => frame),
      ),
    )) {
      reached.set(each, (reached.get(each) ?? 0) + 1);
    }
  }, settings(500));
  console.log(JSON.stringify({ compared, ordered, reached: Object.fromEntries(reached) }));
  expect(ordered).toBeGreaterThan(0);
  for (const each of ["cell", "count", "set", "map", "sequence", "text", "tree"]) {
    expect(reached.get(each) ?? 0, each).toBeGreaterThan(0);
  }
}, 1_200_000);

type Ranks = (kind: string, frames: string[], queries: string) => string;

/** One container's rank reads: pages as `[offset, count]`. */
interface RankQuery {
  readonly container: string;
  readonly text: boolean;
  readonly pages: readonly (readonly [number, number])[];
}

/** Every sequence and text container the frames edit; no pages yet. */
const rankContainers = (frames: readonly Frame[]): RankQuery[] => {
  const named = new Map<string, boolean>();
  for (const { group } of frames) {
    for (const operation of group.operations) {
      if (operation.type === "sequenceInsert" || operation.type === "sequenceMove") {
        named.set(operation.containerId, false);
      }
      if (operation.type === "textInsert") named.set(operation.containerId, true);
    }
  }
  return [...named].map(([container, text]) => ({ container, text, pages: [] }));
};

/** Pages drawn across a container's rendered `length`: an offset and up to 8 items from it. */
const rankPages = (tc: hegel.TestCase, length: number): [number, number][] =>
  tc
    .draw(
      gs.arrays(
        gs.tuples(
          gs.integers({ minValue: 0, maxValue: length }),
          gs.integers({ minValue: 0, maxValue: 8 }),
        ),
        { minSize: 1, maxSize: 3 },
      ),
    )
    .map(([offset, count]) => [offset, Math.min(count, length - offset)]);

/** The rank reads `queries` names, as the arena's order answers them. */
const orderRanks = async (order: Order, queries: readonly RankQuery[]): Promise<unknown[]> =>
  await Promise.all(
    queries.map(async ({ container, text, pages }) => ({
      length: await order.length(container),
      pages: await Promise.all(
        pages.map(async ([offset, count]) =>
          text
            ? {
                text: await order.text(container, offset, count),
                scalars: await order.scalars(container, offset, count),
              }
            : (await order.elements(container, offset, count)).map(({ element }) => element),
        ),
      ),
    })),
  );

/**
 * At every cut of a drawn fold cadence over any drawn history, the device engine and the arena's
 * order give one answer to every rank read of every sequence and text: the rendered length and
 * a page from a drawn offset.
 */
test("the device engine and the arena order agree on every rank read at every fold cut", async () => {
  const ranks = (nativeModule() as unknown as { testkitMergeRanks?: Ranks }).testkitMergeRanks;
  if (ranks === undefined) throw new Error("build the native artifact with testkit");
  let compared = 0;
  const reached = { sequence: 0, text: 0 };
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc, true);
    const order = placement(raw.map((frame) => Frame.decode(frame)));
    if (order.length === 0) return;
    const cuts = tc
      .draw(gs.arrays(gs.integers({ minValue: 1, maxValue: order.length }), { maxSize: 3 }))
      .toSorted((left, right) => left - right);
    const index = new Index();
    let at = 0;
    for (const cut of [...cuts, order.length]) {
      if (cut <= at) continue;
      if (!(await index.fold(order.slice(at, cut)))) return;
      at = cut;
      const folded = order.slice(0, at).map(({ frame }) => frame);
      const device = (queries: readonly RankQuery[]): unknown[] =>
        JSON.parse(
          ranks(
            kind,
            folded.map((frame) => hex(frame.bytes)),
            JSON.stringify(queries),
          ),
        ) as unknown[];
      const named = rankContainers(folded);
      const queries = device(named).map((answer, at) => {
        const length = record(answer)?.length;
        const query = named[at]!;
        return typeof length === "number" ? { ...query, pages: rankPages(tc, length) } : query;
      });
      const answers = device(queries);
      const active = queries.filter((_, at) => answers[at] !== null);
      const expected = answers.filter((answer) => answer !== null);
      expect(await orderRanks(index.order, active), `cut ${at}`).toEqual(expected);
      for (const { text } of active) reached[text ? "text" : "sequence"] += 1;
      compared += active.length;
    }
  }, settings(300));
  console.log(JSON.stringify({ compared, reached }));
  expect(reached.sequence).toBeGreaterThan(0);
  expect(reached.text).toBeGreaterThan(0);
}, 1_200_000);

/** Every order `count` groups can be delivered in. */
const permutations = (count: number): number[][] =>
  count === 0
    ? [[]]
    : permutations(count - 1).flatMap((shorter) =>
        Array.from({ length: count }, (_, at) => shorter.toSpliced(at, 0, count - 1)),
      );

// Root-map edits for `testkitMergeAuthor`: `[0, action, key, 0, value]` targets the root, an even
// action assigns and an odd one retracts, key 0 is "a" and 1 is "b", value 0 and 8 are the
// integers 0 and 1, 160 publishes a new tree and 164 a new map.
const assign = (key: number, value: number) => [0, 0, key, 0, value];
const retract = (key: number) => [0, 1, key, 0, 0];
const TREE = 160;
const MAP = 164;

/**
 * The retraction law's shrunk counterexamples: a retraction covers its own group's earlier
 * assignment and every assignment its author saw replaced, and nothing it did not see, so each
 * history reads the same in both engines and the values index under every delivery order.
 */
test.each([
  {
    name: "a retraction covers its own group's assignment beside a concurrent retraction",
    steps: [
      [0, 0, [assign(0, 0)]],
      [0, 0, [retract(0)]],
      [1, 1, [assign(0, TREE), retract(0)]],
    ],
    entries: [],
  },
  {
    name: "a retraction covers a publication its author saw replaced",
    steps: [
      [0, 0, [assign(1, TREE)]],
      [0, 0, [assign(1, 0), retract(1)]],
    ],
    entries: [],
  },
  {
    name: "a later group's retraction covers a replaced publication and its replacer",
    steps: [
      [0, 0, [assign(1, MAP)]],
      [0, 0, [assign(1, 8)]],
      [1, 0, [retract(1)]],
    ],
    entries: [],
  },
  {
    name: "a retraction leaves the replacer it did not see",
    steps: [
      [0, 0, [assign(1, MAP)]],
      [1, 0, [retract(1)]],
      [0, 0, [assign(1, 8)]],
    ],
    entries: [{ key: "b", value: { type: "integer", value: "1" } }],
  },
])("retraction: $name", async ({ steps, entries }) => {
  const { apply, author } = native();
  const authored = author("doc", JSON.stringify(steps)).map((frame) => {
    if (frame === null) throw new Error("a pinned step authors nothing");
    return unhex(frame);
  });
  const root = { kind: "map", entries };
  for (const order of permutations(authored.length)) {
    const delivered = order.flatMap((index) => authored[index] ?? []);
    const applied = delivered.map(() => "applied");
    const left = typescript("doc", delivered);
    expect({ order, root: left.observed, verdicts: left.verdicts }).toMatchObject({
      order,
      root: { [ROOT]: root },
      verdicts: applied,
    });
    expect({ order, ...rust(apply, "doc", delivered) }).toEqual({ order, ...left });
    const folded = placement(delivered.map((frame) => Frame.decode(frame)));
    const cuts = Array.from({ length: folded.length + 1 }, (_, cut) => cut);
    expect((await certify("doc", folded, cuts))?.checked).toBeGreaterThan(0);
  }
});

const CANONICAL_NAN = 0x7ff8_0000_0000_0000n;
const INT64 = 2n ** 63n;

/** What placing `frames` says of each group, as a field's clock says it. */
const placed = (placements: readonly Placed[]): Causal => {
  const by = new Map(placements.map((each) => [each.frame.group.id, each]));
  return { height: (id) => by.get(id)?.height, cut: (id) => by.get(id)?.context };
};

/** A value a field holds: every Convex type, an integer past int64, and a container reference. */
const drawnValue = (tc: hegel.TestCase, depth: number): MergeValue => {
  switch (tc.draw(gs.integers({ minValue: 0, maxValue: depth > 0 ? 8 : 6 }))) {
    case 0:
      return { kind: "null" };
    case 1:
      return { kind: "boolean", value: tc.draw(gs.booleans()) };
    case 2:
      return { kind: "string", value: tc.draw(gs.text({ maxSize: 4 })) };
    case 3:
      return {
        kind: "bigint",
        value: tc.draw(gs.bigIntegers({ minValue: -(2n ** 70n), maxValue: 2n ** 70n })),
      };
    case 4: {
      const bits = tc.draw(gs.bigIntegers({ minValue: 0n, maxValue: 2n ** 64n - 1n }));
      const nan =
        (bits & 0x7ff0_0000_0000_0000n) === 0x7ff0_0000_0000_0000n &&
        (bits & 0xf_ffff_ffff_ffffn) !== 0n;
      return { kind: "number", bits: nan ? CANONICAL_NAN : bits };
    }
    case 5:
      return { kind: "bytes", value: tc.draw(gs.binary({ maxSize: 4 })) };
    case 6: {
      const operationId = tc.draw(gs.binary({ minSize: 26, maxSize: 26 }));
      operationId[0] = operationId[0]! | 1;
      return { kind: "container", operationId };
    }
    case 7:
      return {
        kind: "array",
        items: Array.from({ length: tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) }, () =>
          drawnValue(tc, depth - 1),
        ),
      };
    default: {
      const keys = [
        ...new Set(tc.draw(gs.arrays(gs.text({ maxSize: 3 }), { maxSize: 3 }))),
      ].toSorted((left, right) => compareBytes(utf8.encode(left), utf8.encode(right)));
      return {
        kind: "object",
        entries: keys.map((key) => ({ key, value: drawnValue(tc, depth - 1) })),
      };
    }
  }
};

const utf8 = new TextEncoder();

/** Whether Convex has a type for `value`: no container reference, no integer past int64. */
const convex = (value: MergeValue): boolean => {
  switch (value.kind) {
    case "container":
      return false;
    case "bigint":
      return value.value >= -INT64 && value.value < INT64;
    case "array":
      return value.items.every(convex);
    case "object":
      return value.entries.every((entry) => convex(entry.value));
    default:
      return true;
  }
};

/** Convex's own value order, `impl Ord for ConvexValue` in convex-backend `crates/value/src/sorting.rs`. */
const RANK = {
  null: 1,
  bigint: 2,
  number: 3,
  boolean: 4,
  string: 5,
  bytes: 6,
  array: 7,
  object: 10,
};
const sign = (value: number | bigint): number => (value > 0 ? 1 : value < 0 ? -1 : 0);
const float = (bits: bigint): number =>
  new DataView(new BigUint64Array([bits]).buffer).getFloat64(0, true);
const totalOrder = (left: number, right: number): number => {
  if (Number.isNaN(left) || Number.isNaN(right))
    return Number(Number.isNaN(left)) - Number(Number.isNaN(right));
  if (left === 0 && right === 0)
    return Number(!Object.is(left, -0)) - Number(!Object.is(right, -0));
  return sign(left - right);
};
const ordered = (left: MergeValue, right: MergeValue): number => {
  const rank = (value: MergeValue) => RANK[value.kind as keyof typeof RANK];
  if (rank(left) !== rank(right)) return sign(rank(left) - rank(right));
  switch (left.kind) {
    case "bigint":
      return sign(left.value - (right as typeof left).value);
    case "number":
      return totalOrder(float(left.bits), float((right as typeof left).bits));
    case "boolean":
      return Number(left.value) - Number((right as typeof left).value);
    case "string":
      return sign(compareBytes(utf8.encode(left.value), utf8.encode((right as typeof left).value)));
    case "bytes":
      return sign(compareBytes(left.value, (right as typeof left).value));
    case "array": {
      const other = (right as typeof left).items;
      for (let at = 0; at < Math.min(left.items.length, other.length); at += 1) {
        const order = ordered(left.items[at]!, other[at]!);
        if (order !== 0) return order;
      }
      return sign(left.items.length - other.length);
    }
    case "object": {
      const other = (right as typeof left).entries;
      for (let at = 0; at < Math.min(left.entries.length, other.length); at += 1) {
        const key = sign(
          compareBytes(utf8.encode(left.entries[at]!.key), utf8.encode(other[at]!.key)),
        );
        if (key !== 0) return key;
        const order = ordered(left.entries[at]!.value, other[at]!.value);
        if (order !== 0) return order;
      }
      return sign(left.entries.length - other.length);
    }
    default:
      return 0;
  }
};

/**
 * A set keys its members by Convex's index key: both engines spell the same bytes for any value,
 * and for any two values Convex has a type for, the keys compare as Convex orders the values.
 */
test("both engines key a set member by Convex's index key, in Convex's value order", () => {
  const key = (nativeModule() as unknown as { testkitMergeKey?: (value: string) => string })
    .testkitMergeKey;
  if (key === undefined) throw new Error("build the native artifact with testkit");
  hegel.test((tc) => {
    const [left, right] = [drawnValue(tc, 2), drawnValue(tc, 2)];
    for (const value of [left, right]) {
      expect(key(hex(encodeValue(value)))).toBe(scalarKey(scalar(value)));
    }
    if (convex(left) && convex(right)) {
      const keys = sign(
        compareBytes(unhex(scalarKey(scalar(left))), unhex(scalarKey(scalar(right)))),
      );
      expect(keys).toBe(ordered(left, right));
    }
  }, settings(300));
});
