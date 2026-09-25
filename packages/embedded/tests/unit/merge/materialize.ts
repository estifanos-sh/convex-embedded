import * as hegel from "@hegeldev/hegel";
import { expect, test, vi } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { State } from "../../../src/merge/state";
import { history, settings } from "../../testkit/merge/history";

const counted = vi.hoisted(() => ({ comparisons: 0 }));

vi.mock("../../../src/merge/priority", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../../src/merge/priority")>();
  return {
    ...original,
    comparePriority: (...args: Parameters<typeof original.comparePriority>) => {
      counted.comparisons += 1;
      return original.comparePriority(...args);
    },
  };
});

const STEPS = 60;
const SCALE = 10;

type Work = {
  readonly bytes: number;
  readonly comparisons: number;
  readonly encoded: number;
  readonly laid: number;
};

/** What materializing a text field and listing its inert operations costs, in counted units. */
function work(frames: readonly Uint8Array[]): Work {
  const engine = new FieldEngine(0n);
  for (const frame of frames) engine.import(frame.slice().buffer, "text");
  const encoder = vi.spyOn(TextEncoder.prototype, "encode");
  const layout = vi.spyOn(State, "topology");
  counted.comparisons = 0;
  let encoded = 0;
  let laid = 0;
  try {
    engine.materialized("text");
    engine.inert("text");
    encoded = encoder.mock.calls.reduce((total, [input]) => total + (input?.length ?? 0), 0);
    laid = layout.mock.results.reduce(
      (total, result) => total + (result.type === "return" ? result.value.length : 0),
      0,
    );
  } finally {
    encoder.mockRestore();
    layout.mockRestore();
  }
  return {
    bytes: frames.reduce((total, frame) => total + frame.length, 0),
    comparisons: counted.comparisons,
    encoded,
    laid,
  };
}

/**
 * Text materialization costs what the text holds times a logarithmic factor: a drawn text history
 * and its first tenth, marks and concurrent authors included, grow each counted unit — priority
 * comparisons, bytes encoded to compare, scalars laid out — no faster than the history. Deriving
 * each mark's author cut from scratch made the history × marks product.
 */
test("text materialization work grows no faster than its history", () => {
  let cases = 0;
  hegel.test((tc) => {
    const { frames } = history(tc, STEPS * SCALE, "text");
    const small = work(frames.slice(0, Math.ceil(frames.length / SCALE)));
    const large = work(frames);
    if (small.bytes === 0) return;
    cases += 1;
    const ratio = large.bytes / small.bytes;
    console.info(JSON.stringify({ ratio, small, large }));
    for (const unit of ["comparisons", "encoded", "laid"] as const) {
      // Twice the size ratio leaves room for the logarithmic factor of sorting.
      expect(large[unit], unit).toBeLessThanOrEqual(2 * ratio * Math.max(small[unit], 1));
    }
  }, settings(6));
  expect(cases).toBeGreaterThan(0);
}, 600_000);
