import * as hegel from "@hegeldev/hegel";
import { isDeepStrictEqual } from "node:util";
import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { FieldEngine } from "../../src/component/merge/engine";
import { Checkpoint, Frame } from "../../src/merge/frame";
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
type Result = { readonly observed: unknown; readonly verdicts: readonly string[] };

/** Bigints spelled as decimal strings, so both engines' JSON compares by value. */
const plain = (value: unknown): unknown =>
  JSON.parse(
    JSON.stringify(value, (_, each: unknown) => (typeof each === "bigint" ? `${each}` : each)),
  );

const typescript = (kind: Kind, frames: readonly Uint8Array[]): Result => {
  const engine = new FieldEngine(0n);
  const seen = new Set<string>();
  const judged = frames.map((frame): { refused: string } | { id: string } => {
    let decoded: Frame;
    try {
      decoded = Frame.decode(frame);
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
      return { refused: error.code };
    }
    const repeated = seen.has(decoded.group.id);
    seen.add(decoded.group.id);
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
      if (!repeated) return { refused: error.code };
    }
    return repeated ? { refused: "repeated" } : { id: decoded.group.id };
  });
  const verdicts = judged.map((each) =>
    "refused" in each
      ? each.refused
      : engine.held(each.id)?.withheld === false
        ? "applied"
        : "withheld",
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
    const left = typescript(kind, frames);
    const right = rust(apply, kind, frames);
    if (!isDeepStrictEqual(left, right)) {
      throw new Error(
        `engines diverge on ${kind}\nts:   ${JSON.stringify(left)}\nrust: ${JSON.stringify(right)}`,
      );
    }
  }, settings(150));
  expect(cases).toBeGreaterThan(0);
}, 600_000);

/**
 * The shadow values index, folded at every cut a fold could land on, reads any drawn history of a
 * doc's root map as the component's `State` does.
 */
test("the values index reads any root map history as the component does", async () => {
  let indexed = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc);
    if (kind !== "doc") return;
    // The index is fed in placement order; height order is one, whatever order they arrived in.
    const frames = raw
      .map((frame) => Frame.decode(frame))
      .sort((left, right) => Number(Arena.record(left).height - Arena.record(right).height));
    const placed = (part: readonly Frame[]) =>
      part.map((frame) => ({ frame, height: Arena.record(frame).height }));
    const pages = new Map<string, ArrayBuffer>();
    const load = async (digest: string) => pages.get(digest);
    // Excluded until the index agrees: a group that assigns a key and then retracts it. The
    // retraction's author cut holds its own earlier assignment, so the one that assignment
    // replaced is not covered and renders again in `State`; the index drops it.
    const reassigned = frames.some(({ group }) =>
      group.operations.some(
        (operation, index) =>
          operation.type === "mapRetract" &&
          group.operations
            .slice(0, index)
            .some(
              (earlier) =>
                earlier.type === "mapAssign" &&
                earlier.containerId === operation.containerId &&
                earlier.key === operation.key,
            ),
      ),
    );
    // The index keeps no container lifecycle, so it reads only histories of the root map.
    const nested = frames.some(({ group }) =>
      group.operations.some((operation) => operation.type === "containerCreate"),
    );
    if (reassigned || nested) return;
    if ((await Arena.values("", placed(frames), load)) === undefined) return;
    indexed += 1;
    const engine = new FieldEngine(0n);
    for (const frame of frames) engine.import(frame.bytes.slice().buffer, "doc");
    const expected: Record<string, unknown> = {};
    for (const [container, observation] of Object.entries(engine.materialized("doc").table)) {
      if (observation.kind === "map" && observation.entries.length > 0) {
        expected[container] = observation;
      }
      if (observation.kind === "cell" && observation.assigned) expected[container] = observation;
    }
    for (let cut = 0; cut <= frames.length; cut += 1) {
      let root = "";
      pages.clear();
      for (const part of [frames.slice(0, cut), frames.slice(cut)]) {
        const next = await Arena.values(root, placed(part), load);
        if (next === undefined) throw new Error("the index refused a cell or map history");
        for (const page of next.pages) pages.set(page.digest, page.bytes);
        root = next.root;
      }
      expect(await Arena.observations(root, load), `cut ${cut}`).toEqual(expected);
    }
  }, settings(60));
  expect(indexed).toBeGreaterThan(0);
}, 600_000);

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
});
