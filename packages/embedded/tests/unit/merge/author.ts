import { describe, expect, it } from "vitest";

import { Frame, decodePrelude } from "../../../src/merge/frame.js";

describe("authoring one atomic group", () => {
  const header = {
    groupId: new Uint8Array(24).fill(0x11),
    epoch: 3n,
    authorContextRoot: new Uint8Array(32).fill(0x22),
  };

  it("declares the length of the bytes it actually produced", () => {
    const frame = new Frame(header, [
      { type: "cellAssign", address: null, value: { kind: "string", value: "hi" } },
    ]).bytes;
    const prelude = decodePrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", declaredBytes: frame.length });
  });

  it("refuses a group with no operations", () => {
    expect(() => new Frame(header, [])).toThrow();
  });
});
