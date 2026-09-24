import { describe, expect, it } from "vitest";

import { Frame, decodePrelude } from "../../../src/merge/frame.js";
import { hex } from "../../../src/merge/identity.js";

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

describe("authoring a visibility control", () => {
  const header = {
    groupId: new Uint8Array(24).fill(0x55),
    epoch: 1n,
    authorContextRoot: new Uint8Array(32).fill(0x66),
  };

  it("is a group of exactly one operation", () => {
    const target = new Uint8Array(24).fill(0x77);
    const frame = new Frame(header, [
      { type: "groupVisibilityAssign", groupId: target, visible: false },
    ]).bytes;
    const prelude = decodePrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", operationCount: 1 });

    const [operation] = Frame.decode(frame).operations;
    // Hiding a group is never an incidental side effect of an edit about something else.
    expect(operation).toMatchObject({ type: "groupVisibilityAssign", visible: false });
    expect(hex((operation as { groupId: Uint8Array }).groupId)).toBe(hex(target));
  });

  it("distinguishes hiding from revealing", () => {
    const target = new Uint8Array(24).fill(0x77);
    expect(
      hex(
        new Frame(header, [{ type: "groupVisibilityAssign", groupId: target, visible: true }])
          .bytes,
      ),
    ).not.toBe(
      hex(
        new Frame(header, [{ type: "groupVisibilityAssign", groupId: target, visible: false }])
          .bytes,
      ),
    );
  });
});
