import * as hegel from "@hegeldev/hegel";
import { isDeepStrictEqual } from "node:util";
import { expect, test } from "vitest";

import { Arena, type ArenaLeaf, type ArenaRead } from "../../src/component/merge/arena";
import { FieldEngine } from "../../src/component/merge/engine";
import { Checkpoint, Frame, ROOT, Update } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { Refusal } from "../../src/merge/refusal";
import { delivery, history, settings, type Kind } from "../testkit/merge/history";
import * as gs from "@hegeldev/hegel/generators";
import { nativeModule } from "../testkit/native";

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
        authorContext: decoded.context.leaves,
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

/** `frames` with the height each is placed at, in placement order. */
const placed = (frames: readonly Frame[]) =>
  frames
    .map((frame) => ({ frame, height: Arena.record(frame).height }))
    .sort((left, right) => Number(left.height - right.height));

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

/**
 * The values index folded at every cut a fold could land on, each read as the containers it
 * holds; `undefined` for a history it does not keep (a container other than a cell or a map).
 */
const indexed = async (
  frames: readonly Frame[],
): Promise<Record<string, unknown>[] | undefined> => {
  const pages = new Map<string, ArrayBuffer>();
  const read: ArenaRead = async (ranges) =>
    new Map(
      [...pages].filter(([position]) =>
        ranges.some(([first, last]) => position >= first && position <= last),
      ),
    );
  const order = placed(frames);
  if ((await Arena.values([], order, read)) === undefined) return undefined;
  const cuts: Record<string, unknown>[] = [];
  let whole: string | undefined;
  for (let cut = 0; cut <= order.length; cut += 1) {
    let directory: readonly ArenaLeaf[] = [];
    let root = "";
    pages.clear();
    for (const part of [order.slice(0, cut), order.slice(cut)]) {
      const next = await Arena.values(directory, part, read);
      if (next === undefined) throw new Error("the index refused a cell or map history");
      for (const position of next.removed) pages.delete(position);
      for (const [position, bytes] of next.written) pages.set(position, bytes.slice().buffer);
      directory = next.directory;
      root = next.root;
    }
    // The shape is the entry set's alone, so every cut publishes one root.
    whole ??= root;
    expect(root).toBe(whole);
    cuts.push(await Arena.observations(directory, read));
  }
  return cuts;
};

/** What `State` reads for the containers the index keeps: every assigned cell and nonempty map. */
const kept = (engine: FieldEngine): Record<string, unknown> => {
  const out: Record<string, unknown> = {};
  for (const [container, observation] of Object.entries(engine.materialized("doc").table)) {
    if (observation.kind === "map" && observation.entries.length > 0) out[container] = observation;
    if (observation.kind === "cell" && observation.assigned) out[container] = observation;
  }
  return out;
};

/**
 * The values index, folded at every cut a fold could land on, reads any drawn history of a doc
 * as the component's `State` and the Rust engine do. The index keeps no container lifecycle, so a
 * history that creates containers is compared on its root map alone.
 */
test("the values index, TypeScript and Rust read any doc history alike", async () => {
  const { apply } = native();
  let compared = 0;
  let republished = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc);
    if (kind !== "doc") return;
    const frames = raw.map((frame) => Frame.decode(frame));
    const cuts = await indexed(frames);
    if (cuts === undefined) return;
    compared += 1;
    const engine = new FieldEngine(0n);
    for (const { frame } of placed(frames)) engine.import(frame.bytes.slice().buffer, "doc");
    expect(rust(apply, "doc", raw).observed).toEqual(plain(engine.materialized("doc").table));
    const nested = frames.some(({ group }) =>
      group.operations.some((operation) => operation.type === "containerCreate"),
    );
    if (
      frames.some(({ group }) =>
        group.operations.some(
          (operation, at) =>
            operation.type === "containerCreate" &&
            group.operations.slice(at).some((later) => later.type === "mapRetract"),
        ),
      )
    ) {
      republished += 1;
    }
    const expected = kept(engine);
    for (const [cut, observed] of cuts.entries()) {
      if (nested) expect(observed[ROOT], `cut ${cut}`).toEqual(expected[ROOT]);
      else expect(observed, `cut ${cut}`).toEqual(expected);
    }
  }, settings(60));
  expect(compared).toBeGreaterThan(0);
  expect(republished).toBeGreaterThan(0);
}, 600_000);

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
    const cuts = await indexed(delivered.map((frame) => Frame.decode(frame)));
    for (const observed of cuts ?? []) {
      expect({ order, root: plain(observed[ROOT] ?? { kind: "map", entries: [] }) }).toEqual({
        order,
        root,
      });
    }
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
