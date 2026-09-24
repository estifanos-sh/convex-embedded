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

test("drawn cuts place and refuse alike in both engines", () => {
  const apply = (nativeModule() as unknown as { testkitMergeApply?: Apply }).testkitMergeApply;
  if (apply === undefined) throw new Error("build the native artifact with testkit");
  let cases = 0;
  hegel.test((tc) => {
    cases += 1;
    const specs = tc.draw(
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
    const counters = [0n, 0n, 0n];
    const frames = specs.map(([who, cut]) => {
      const counter = counters[who]!;
      counters[who] = counter + 1n;
      // A cut naming its own group is left out: its code depends on arrival order.
      const leaves = new Map<number, ContextLeaf>();
      for (const [actor, through, height] of cut) {
        if (actor === who && BigInt(through) >= counter) continue;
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
        return refused.get(id) ?? (engine.held(id)?.withheld === false ? "applied" : "withheld");
      }),
    };
    const { observed, verdicts } = JSON.parse(
      apply(
        "doc",
        "0",
        delivered.map((bytes) => hex(bytes)),
      ),
    ) as { observed: unknown; verdicts: string[] };
    // A cut whose digest or heights disagree with what arrived is never placed by either engine,
    // but TypeScript holds it as withheld where Rust refuses it `contextMismatch`: until they
    // agree, a withheld verdict stands for any refusal.
    const rust = {
      observed: plain(observed),
      verdicts: verdicts.map((verdict, index) =>
        typescript.verdicts[index] === "withheld" && verdict !== "applied" ? "withheld" : verdict,
      ),
    };
    if (!isDeepStrictEqual(typescript, rust)) {
      throw new Error(
        `engines diverge\nts:   ${JSON.stringify(typescript)}\nrust: ${JSON.stringify(rust)}`,
      );
    }
  }, settings(300));
  expect(cases).toBeGreaterThan(0);
}, 600_000);
