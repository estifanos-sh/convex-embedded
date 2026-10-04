import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { convexToJson } from "convex/values";

import { canonicalJson } from "../../src/lib/hash";

const word = gs
  .arrays(gs.sampledFrom(["a", "b", " ", "é", "😀"]), { maxSize: 8 })
  .map((scalars: string[]) => scalars.join(""));

/** A Convex value: every leaf type, the floats JSON cannot spell among them, nested. */
export function drawConvex(tc: hegel.TestCase, depth: number): unknown {
  const leaf = tc.draw(gs.integers({ minValue: 0, maxValue: depth > 0 ? 8 : 6 }));
  switch (leaf) {
    case 0:
      return tc.draw(gs.sampledFrom([Number.NaN, Infinity, -Infinity, -0, 0, 1.5, -2]));
    case 1:
      return BigInt(tc.draw(gs.integers({ minValue: -(2 ** 40), maxValue: 2 ** 40 })));
    case 2:
      return Uint8Array.from(
        tc.draw(gs.arrays(gs.integers({ minValue: 0, maxValue: 255 }), { maxSize: 4 })),
      ).buffer;
    case 3:
      return tc.draw(word);
    case 4:
      return tc.draw(gs.booleans());
    case 5:
      return null;
    case 6:
      return tc.draw(gs.sampledFrom([Number.NaN, -0, Infinity]));
    case 7:
      return Array.from({ length: tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) }, () =>
        drawConvex(tc, depth - 1),
      );
    default:
      return Object.fromEntries(
        tc
          .draw(gs.arrays(gs.sampledFrom(["a", "b", "c"]), { maxSize: 3 }))
          .map((key) => [key, drawConvex(tc, depth - 1)]),
      );
  }
}

/** A value as Convex compares it: its Convex JSON, which tells NaN, -0 and int64 apart. */
export const convexOf = (value: unknown): string => canonicalJson(convexToJson(value as never));
