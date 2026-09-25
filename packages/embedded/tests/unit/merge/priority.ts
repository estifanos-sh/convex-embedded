import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { compareBytes } from "../../../src/merge/identity";
import { compareText } from "../../../src/merge/priority";
import { settings } from "../../testkit/merge/history";

const encoder = new TextEncoder();
const sign = (value: number): number => Math.sign(value);

/** Surrogate pairs, lone surrogates and units above the surrogate range are where code-unit order and UTF-8 order part. */
const units = gs.arrays(
  gs.oneOf(
    gs.integers({ minValue: 0, maxValue: 0x7f }),
    gs.integers({ minValue: 0xd800, maxValue: 0xdfff }),
    gs.integers({ minValue: 0xe000, maxValue: 0xffff }),
    gs.integers({ minValue: 0x80, maxValue: 0xd7ff }),
  ),
  { maxSize: 6 },
);

test("text compares in the order of its UTF-8 bytes", () => {
  hegel.test((tc) => {
    const prefix = String.fromCharCode(...tc.draw(units));
    const left = prefix + String.fromCharCode(...tc.draw(units));
    const right = prefix + String.fromCharCode(...tc.draw(units));
    expect(sign(compareText(left, right))).toBe(
      sign(compareBytes(encoder.encode(left), encoder.encode(right))),
    );
  }, settings(500));
});
