import { describe, expect, test } from "vitest";

import { componentPath, referencePath } from "../../src/server/hosted";

describe("explicit function placement", () => {
  test("a Convex component proxy, which traps only get, still names its path", () => {
    const proxy: unknown = new Proxy(
      {},
      {
        get: (_, prop) =>
          prop === Symbol.for("toReferencePath")
            ? "_reference/childComponent/embedded/merge/remove"
            : undefined,
      },
    );
    expect(componentPath(proxy)).toBe("_reference/childComponent/embedded/merge/remove");
    expect(componentPath({ [Symbol.for("toReferencePath")]: "components/other:fn" })).toBe(
      undefined,
    );
    expect(referencePath(null)).toBe(undefined);
  });
});
