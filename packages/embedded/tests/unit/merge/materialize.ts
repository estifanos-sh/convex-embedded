import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { itemId, operationText } from "../../../src/merge/frame";
import { type InertReference, Materialized } from "../../../src/merge/materialize";
import { type Observation, State } from "../../../src/merge/state";
import { history, settings } from "../../testkit/merge/history";
import { Scaling } from "../../testkit/scaling";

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
  const engine = new FieldEngine();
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

/**
 * A root map naming `distinct` containers the table does not hold, `distinct * repeat` times in an
 * order the odd `stride` permutes, and the ids in the order the walk meets them.
 */
function missing(distinct: number, repeat: number, stride: number) {
  const order = Array.from(
    { length: distinct * repeat },
    (_, at) => `missing-${(at * stride) % distinct}`,
  );
  const root: Observation = {
    kind: "map",
    entries: order.map((containerId, at) => ({
      key: `k${String(at).padStart(6, "0")}`,
      value: { type: "container", containerId, kind: "map" },
    })),
  };
  return { table: { root }, order };
}

/** The inert listing of `missing`'s root, and the references compared or looked up to list it. */
function listed(distinct: number, repeat: number, stride: number): number {
  const { table, order } = missing(distinct, repeat, stride);
  let compared = 0;
  vi.spyOn(Array.prototype, "some").mockImplementation(function (
    this: unknown[],
    predicate: (value: unknown, index: number, array: unknown[]) => unknown,
  ) {
    for (const [index, value] of this.entries()) {
      compared += 1;
      if (predicate(value, index, this)) return true;
    }
    return false;
  });
  const lookups = vi.spyOn(Set.prototype, "has");
  let inert: readonly InertReference[];
  let work: number;
  try {
    inert = new Materialized(table).inert("root");
    work = compared + lookups.mock.calls.length;
  } finally {
    vi.restoreAllMocks();
  }
  expect(inert.map(({ containerId }) => containerId)).toEqual([...new Set(order)]);
  expect(inert.every(({ reason }) => reason === "unknownReference")).toBe(true);
  return work;
}

/**
 * A projection records each inert reference once in work linear in the references it meets: drawn
 * references, each met one to four times in a permuted order, cost comparisons and lookups that
 * grow no faster than the references, and the listing is each one once, first met first.
 * `crates/storage/tests/cost/inert.rs` holds the Rust projection to the same bound.
 */
test("listing a projection's inert references grows no faster than them as it scales", async () => {
  const scaling = new Scaling(
    [Scaling.linear("distinct", 30, 307), Scaling.linear("repeat", 1, 4)],
    {
      slack: { work: 64 },
    },
  );
  await hegel.testAsync(async (tc) => {
    const stride = tc.draw(gs.integers({ minValue: 1, maxValue: 10_000 })) * 2 + 1;
    await scaling.check(tc, (shape) => ({
      work: listed(shape["distinct"] ?? 0, shape["repeat"] ?? 0, stride),
    }));
  }, settings(8));
}, 600_000);

/**
 * A list item's or tree node's `_id` is opaque: its creating operation's twenty-six bytes,
 * base64url without padding, for every actor, counter and 16-bit ordinal. It names no actor and no
 * counter as text, it reads back to exactly those bytes, and two operations never share one.
 */
test("an item's _id is its operation's twenty-six bytes, opaque and one per operation", () => {
  hegel.test((tc) => {
    const operation = () => {
      const bytes = new Uint8Array(26);
      for (let at = 0; at < 26; at += 1)
        bytes[at] = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      bytes[15] = (bytes[15] ?? 0) | 1;
      return bytes;
    };
    const left = operation();
    const right = operation();
    const id = itemId(operationText(left));
    expect(id).toMatch(/^[A-Za-z0-9_-]{35}$/);
    expect(id).not.toContain(operationText(left).split(":")[0]);
    const decoded = Uint8Array.from(
      atob(id.replaceAll("-", "+").replaceAll("_", "/") + "="),
      (character) => character.charCodeAt(0),
    );
    expect(decoded).toEqual(left);
    if (operationText(left) !== operationText(right))
      expect(itemId(operationText(right))).not.toBe(id);
  }, settings(200));
});
