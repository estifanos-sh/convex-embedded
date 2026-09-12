import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test } from "vitest";

const root = join(dirname(fileURLToPath(import.meta.url)), "../../../..");

describe("benchmark workflow", () => {
  test("exercises the release workloads without publishing permissions", () => {
    const workflow = readFileSync(join(root, ".github/workflows/benchmark.yml"), "utf8");

    expect(workflow).toContain("@estifanos-sh/convex-embedded#build:ts");
    expect(workflow).toContain("@estifanos-sh/convex-embedded#native");
    expect(workflow).toContain("@estifanos-sh/convex-embedded#wasm");
    expect(workflow).toContain("@estifanos-sh/convex-embedded#test:node");
    expect(workflow).toContain("@estifanos-sh/convex-embedded#test:stress:node");
    expect(workflow).toContain("cargo test -p storage --features testkit --test migration");
    expect(workflow).toContain("node demos/expo/scripts/native.ts eas");
    expect(workflow).toContain("node packages/embedded/tests/commands/mobile.ts android");
    expect(workflow).toContain("persist-credentials: false");
    expect(workflow).not.toContain("id-token: write");
    expect(workflow).not.toContain("npm publish");
    expect(workflow).not.toContain("contents: write");
  });
});
