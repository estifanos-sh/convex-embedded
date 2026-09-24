import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { isDeepStrictEqual } from "node:util";
import { expect, test } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import type { ContextLeaf } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { Refusal } from "../../src/merge/refusal";
import { settings } from "../testkit/merge/history";
import { frame } from "../testkit/merge/requirement";
import { nativeModule } from "../testkit/native";

/**
 * Causal-context closure across the engines: groups whose cuts name any actors, counters and
 * heights, well-formed or not, delivered in a drawn order. The TypeScript component engine and
 * the Rust engine place the same groups, refuse with the same codes where both refuse, and read
 * the same.
 */

type Apply = (kind: string, epoch: string, frames: string[]) => string;

const ACTORS = [0xa1, 0xb2, 0xc3].map((byte) => new Uint8Array(16).fill(byte));

const plain = (value: unknown): unknown =>
  JSON.parse(
    JSON.stringify(value, (_, each: unknown) => (typeof each === "bigint" ? `${each}` : each)),
  );

type Spec = readonly [number, readonly (readonly [number, number, number])[]];

/** Each spec is an actor's next group over a cut of (actor, through counter, height) leaves. */
const framed = (specs: readonly Spec[]): Uint8Array[] => {
  const counters = [0n, 0n, 0n];
  return specs.map(([who, cut]) => {
    const counter = counters[who]!;
    counters[who] = counter + 1n;
    const leaves = new Map<number, ContextLeaf>();
    for (const [actor, through, height] of cut) {
      leaves.set(actor, {
        actor: ACTORS[actor]!,
        counter: BigInt(through),
        height: BigInt(height),
      });
    }
    return frame(
      ACTORS[who]!,
      counter,
      [...leaves.values()],
      [
        {
          type: "mapAssign",
          address: null,
          key: new TextEncoder().encode(`${who}:${counter}`),
          value: { kind: "null" },
        },
      ],
    ).bytes;
  });
};

/** Both engines' observation and per-frame verdicts for `delivered`, in delivery order. */
const judged = (delivered: readonly Uint8Array[]) => {
  const apply = (nativeModule() as unknown as { testkitMergeApply?: Apply }).testkitMergeApply;
  if (apply === undefined) throw new Error("build the native artifact with testkit");
  const engine = new FieldEngine(0n);
  const refused = new Map<string, string>();
  for (const bytes of delivered) {
    try {
      engine.import(bytes.slice().buffer, "doc");
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
      refused.set(Frame.decode(bytes).group.id, error.code);
    }
  }
  const typescript = {
    observed: plain(engine.materialized("doc").table),
    verdicts: delivered.map((bytes) => {
      const id = Frame.decode(bytes).group.id;
      return (
        refused.get(id) ??
        engine.refusal(id) ??
        (engine.held(id)?.withheld === false ? "applied" : "withheld")
      );
    }),
  };
  const { observed, verdicts } = JSON.parse(
    apply(
      "doc",
      "0",
      delivered.map((bytes) => hex(bytes)),
    ),
  ) as { observed: unknown; verdicts: string[] };
  return { typescript, rust: { observed: plain(observed), verdicts } };
};

test("drawn cuts place and refuse alike in both engines", () => {
  let cases = 0;
  hegel.test((tc) => {
    cases += 1;
    const specs: Spec[] = tc.draw(
      gs.arrays(
        gs.tuples(
          gs.integers({ minValue: 0, maxValue: 2 }),
          gs.arrays(
            gs.tuples(
              gs.integers({ minValue: 0, maxValue: 2 }),
              gs.integers({ minValue: 0, maxValue: 3 }),
              gs.integers({ minValue: 1, maxValue: 5 }),
            ),
            { maxSize: 3 },
          ),
        ),
        { minSize: 1, maxSize: 8 },
      ),
    );
    const frames = framed(specs);
    const keys = tc.draw(
      gs.arrays(gs.integers({ minValue: 0, maxValue: 2 ** 31 }), {
        minSize: frames.length,
        maxSize: frames.length,
      }),
    );
    const delivered = frames
      .map((bytes, index) => ({ bytes, key: keys[index] ?? 0, index }))
      .sort((left, right) => left.key - right.key || left.index - right.index)
      .map(({ bytes }) => bytes);
    const { typescript, rust } = judged(delivered);
    if (!isDeepStrictEqual(typescript, rust)) {
      throw new Error(
        `engines diverge\nts:   ${JSON.stringify(typescript)}\nrust: ${JSON.stringify(rust)}`,
      );
    }
  }, settings(300));
  expect(cases).toBeGreaterThan(0);
}, 600_000);

/**
 * The shrunk history: a group claiming a leaf at a height its dependency was not placed at
 * arrives first and is withheld; once the dependency is placed it can never resolve, and both
 * engines refuse it `contextMismatch`.
 */
test("a context that cannot resolve once its leaves are placed is refused in both engines", () => {
  const { typescript, rust } = judged(
    framed([
      [1, []],
      [0, [[1, 0, 5]]],
    ]).reverse(),
  );
  expect(typescript.verdicts).toEqual(["contextMismatch", "applied"]);
  expect(rust).toEqual(typescript);
});
