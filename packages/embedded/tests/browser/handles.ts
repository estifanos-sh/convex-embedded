import { describe, expect, test } from "vitest";

import { runWorker } from "../testkit/browser/worker";
import type { HandlesResult } from "./handlesworker";

/** The files the engine's pool keeps open: `POOL` in `tools/src/tool/commands/build.py`. */
const POOL = 48;
/** How far the report probes: well past any pool a store would keep. */
const MOST = 1_024;

describe("OPFS sync access handles", () => {
  test("a worker holds the engine's whole pool open, and reports how many it can", async () => {
    const worker = new Worker(new URL("./handlesworker.ts", import.meta.url), { type: "module" });
    try {
      const result = await runWorker<HandlesResult>(
        worker,
        { most: MOST, prefix: `handles-${crypto.randomUUID()}` },
        120_000,
        "the handle probe timed out",
        "the handle probe failed",
      );
      console.info(
        "sync access handles",
        JSON.stringify({ browser: navigator.userAgent, most: MOST, ...result }),
      );
      expect(
        result.opened,
        `the browser refused a handle: ${result.refusal}`,
      ).toBeGreaterThanOrEqual(POOL);
    } finally {
      worker.terminate();
    }
  }, 180_000);
});
