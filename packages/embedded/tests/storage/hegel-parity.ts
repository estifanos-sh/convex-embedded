import * as hegel from "@hegeldev/hegel";
import { isDeepStrictEqual } from "node:util";
import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { Lookup } from "../../src/component/merge/lookup";
import { Order } from "../../src/component/merge/order";
import { View } from "../../src/component/merge/view";
import { State } from "../../src/merge/state";
import { FieldEngine, rootKind } from "../../src/component/merge/engine";
import { record } from "../../src/lib/record";
import { Checkpoint, Frame, ROOT, Update } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { Refusal } from "../../src/merge/refusal";
import { delivery, history, settings, type Kind } from "../testkit/merge/history";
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

type Apply = (kind: string, epoch: string, frames: string[]) => string;
type Author = (kind: string, steps: string) => (string | null)[];
type Result = { readonly observed: unknown; readonly verdicts: readonly string[] };

/** Bigints spelled as decimal strings, so both engines' JSON compares by value. */
const plain = (value: unknown): unknown =>
  JSON.parse(
    JSON.stringify(value, (_, each: unknown) => (typeof each === "bigint" ? `${each}` : each)),
  );

const typescript = (kind: Kind, frames: readonly Uint8Array[]): Result => {
  const engine = new FieldEngine(0n);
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
        epoch: decoded.epoch,
        authorContextRoot: unhex(decoded.root),
        witness: decoded.witness,
        requirements: decoded.requirements,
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

/**
 * The frames with, on a drawn one, a copy claiming its group id at another epoch delivered just
 * before it. A refusal claims no identity, so the genuine frame is judged on its own bytes.
 */
const forgedAhead = (tc: hegel.TestCase, frames: readonly Uint8Array[]): Uint8Array[] => {
  const at = tc.draw(gs.integers({ minValue: -1, maxValue: frames.length - 1 }));
  const frame = frames[at];
  if (frame === undefined || frame.length < 36) return [...frames];
  const copy = frame.slice();
  const view = new DataView(copy.buffer);
  view.setBigUint64(28, view.getBigUint64(28, false) + 1n, false);
  return [...frames.slice(0, at), copy, ...frames.slice(at)];
};

const rust = (apply: Apply, kind: Kind, frames: readonly Uint8Array[]): Result => {
  const { observed, verdicts } = JSON.parse(
    apply(
      kind,
      "0",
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
  new DataView(forged.buffer).setBigUint64(28, 1n, false);
  expect(example("doc", [forged, genuine])).toEqual(["foreignEpoch", "applied"]);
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
  expect(code(() => new FieldEngine(0n).import(new ArrayBuffer(0), "doc"))).toBe("truncated");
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

  get read(): TreeRead {
    return this.#values.read;
  }

  /** Fold one slice; `false` when the index does not keep it. */
  async fold(slice: readonly Placed[]): Promise<boolean> {
    for (const { frame, context } of slice) this.#contexts.set(frame.root, context);
    const next = await Arena.values(this.root, slice, {
      values: this.#values.read,
      order: this.#order.read,
    });
    if (next === undefined) return false;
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
        epoch: "0",
        containers: [{ id: ROOT, kind: rootKind(kind) }],
        groups: frames.map(({ group }) => group),
      },
      new Map(placement(frames).map(({ frame, height }) => [frame.group.id, height])),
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
      const slot = {
        kind: range,
        from: { affinity: "left" as const, anchor: "start" },
        to: { affinity: "right" as const, anchor: "end" },
      };
      const located = frames.flatMap((frame) =>
        frame.group.operations.flatMap((operation) =>
          "containerId" in operation && operation.containerId === container
            ? [{ group: frame.group, operation, priority: state.priority(frame.group, operation) }]
            : [],
        ),
      );
      const walked = State.ordered(slot, located, located);
      out.push({
        container,
        index: await index.holders(container, slot, walked?.length ?? 0),
        state: walked,
      });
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

  /** The order the index publishes at its root. */
  /** The field's value as a hosted read takes it from this index alone. */
  async viewed(kind: Kind): Promise<unknown> {
    const tail = { checkpoint: undefined, frames: [], heights: new Map(), effects: 0, bytes: 0 };
    const value = await new View(this.root, this.read, this.#order.read, tail).value(
      rootKind(kind),
    );
    return value === undefined ? "unanswered" : plain(value);
  }

  get order(): Order {
    return new Order(new Lookup(this.root, this.#values.read), this.#order.read);
  }

  async observed(kind: Kind): Promise<unknown> {
    return plain(
      await Arena.observations(rootKind(kind), this.root, this.read, (root) => {
        const context = this.#contexts.get(root);
        if (context === undefined) throw new Error(`no context ${root} was folded`);
        return context;
      }),
    );
  }
}

/** The field's value the engine materializes from `frames`, its root projected. */
const projected = (kind: Kind, frames: readonly Frame[]): unknown => {
  const engine = new FieldEngine(0n);
  for (const frame of frames) engine.import(frame.bytes.slice().buffer, kind);
  return plain(engine.materialized(kind).project(ROOT));
};

/** What the engine materializes from `frames`. */
const materialized = (kind: Kind, frames: readonly Frame[]): unknown => {
  const engine = new FieldEngine(0n);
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
    expect(await index.observed(kind), `cut ${at}`).toEqual(materialized(kind, folded));
    expect(await index.viewed(kind), `cut ${at} viewed`).toEqual(projected(kind, folded));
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

/** One container's rank reads: pages as `[offset, count]`, and anchors whose index is read. */
interface RankQuery {
  readonly container: string;
  readonly text: boolean;
  readonly pages: readonly (readonly [number, number])[];
  readonly anchors: readonly string[];
}

/**
 * Every sequence and text container the frames edit, with every placement or scalar they name
 * as an anchor (rendered, hidden or retracted alike) and one no history holds; no pages yet.
 */
const rankAnchors = (frames: readonly Frame[]): RankQuery[] => {
  const named = new Map<string, { text: boolean; anchors: string[] }>();
  for (const { group } of frames) {
    for (const operation of group.operations) {
      if (operation.type === "sequenceInsert" || operation.type === "sequenceMove") {
        const held = named.get(operation.containerId) ?? { text: false, anchors: [] };
        held.anchors.push(operation.id);
        named.set(operation.containerId, held);
      }
      if (operation.type === "textInsert") {
        const held = named.get(operation.containerId) ?? { text: true, anchors: [] };
        held.anchors.push(
          ...Array.from(operation.text, (_, offset) => `${operation.id}/${offset}`),
        );
        named.set(operation.containerId, held);
      }
    }
  }
  return [...named].map(([container, { text, anchors }]) => ({
    container,
    text,
    pages: [],
    anchors: [...anchors, `${"ff".repeat(16)}:9:0${text ? "/0" : ""}`],
  }));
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
    queries.map(async ({ container, text, pages, anchors }) => ({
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
      positions: await Promise.all(
        anchors.map(async (anchor) => {
          const right = await order.cut(container, { affinity: "right", anchor }, text);
          const left = await order.cut(container, { affinity: "left", anchor }, text);
          return right === undefined || left === undefined ? null : [right.shown, left.shown];
        }),
      ),
    })),
  );

/**
 * At every cut of a drawn fold cadence over any drawn history, the device engine and the arena's
 * order give one answer to every rank read of every sequence and text: the rendered length, a
 * page from a drawn offset, and the index of every placement or scalar the history names on
 * either side, hidden and retracted ones included.
 */
test("the device engine and the arena order agree on every rank read at every fold cut", async () => {
  const ranks = (nativeModule() as unknown as { testkitMergeRanks?: Ranks }).testkitMergeRanks;
  if (ranks === undefined) throw new Error("build the native artifact with testkit");
  let compared = 0;
  const reached = { sequence: 0, text: 0, hidden: 0 };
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
      const anchored = rankAnchors(folded);
      const queries = device(anchored).map((answer, at) => {
        const length = record(answer)?.length;
        const query = anchored[at]!;
        return typeof length === "number" ? { ...query, pages: rankPages(tc, length) } : query;
      });
      const answers = device(queries);
      const active = queries.filter((_, at) => answers[at] !== null);
      const expected = answers.filter((answer) => answer !== null);
      expect(await orderRanks(index.order, active), `cut ${at}`).toEqual(expected);
      for (const { text } of active) reached[text ? "text" : "sequence"] += 1;
      for (const answer of expected) {
        const positions = record(answer)?.positions;
        if (!Array.isArray(positions)) continue;
        reached.hidden += positions.filter(
          (each) => Array.isArray(each) && each[0] === each[1],
        ).length;
      }
      compared += active.length;
    }
  }, settings(300));
  console.log(JSON.stringify({ compared, reached }));
  expect(reached.sequence).toBeGreaterThan(0);
  expect(reached.text).toBeGreaterThan(0);
  expect(reached.hidden).toBeGreaterThan(0);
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

/**
 * A carried checkpoint refuses a frame whose context root its leaves do not digest to, whatever
 * epoch it is carried into, and carrying the honest frames before it into their own epoch changes
 * nothing: a rekey never launders a root.
 */
test("a carried checkpoint refuses any root its leaves do not digest to", () => {
  hegel.test((tc) => {
    const { frames } = history(tc);
    if (frames.length === 0) return;
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: frames.length - 1 }));
    const fill = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
    const forged = frames.map((frame) => frame.slice());
    forged[at]!.fill(fill, 36, 68);
    if (hex(forged[at]!) === hex(frames[at]!)) return;
    const checkpoint = new Checkpoint(forged.map((frame) => Frame.decode(frame)));
    for (const epoch of [0n, 1n, 2n]) {
      expect(() => Checkpoint.decode(checkpoint.encode()).rekey(epoch)).toThrow(/contextMismatch/);
    }
    const honest = new Checkpoint(frames.slice(0, at).map((frame) => Frame.decode(frame)));
    expect(honest.rekey(0n).encode()).toEqual(honest.encode());
  }, settings(100));
}, 600_000);
