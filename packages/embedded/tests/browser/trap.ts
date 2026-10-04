import { describe, expect, test } from "vitest";

import { getTimerTime } from "../../src/lib/time";
import { runWorker } from "../testkit/browser/worker";
import type { TrapVerdict } from "./trapworker";

/**
 * The browser module aborts on a panic. The call that trapped settles `EMBEDDED_INVARIANT` naming
 * the panic, every later call on that instance, its close included, `EMBEDDED_STORE_ENDED`, and the
 * owner reopens the same OPFS path in a fresh instance onto what was durable before the panic.
 * The worker's timeout is only the hang guard.
 */
describe("a panic inside the browser store module", () => {
  for (const later of [1, 4]) {
    test(`ends the instance and the path reopens (${later} later calls)`, async () => {
      const storageId = `trap-${getTimerTime()}-${later}`;
      const worker = new Worker(new URL("./trapworker.ts", import.meta.url), { type: "module" });
      try {
        const verdict = await runWorker<TrapVerdict>(
          worker,
          { storageId, later },
          25_000,
          "the trap worker never settled",
          "the trap worker failed",
        );
        expect(verdict.panicked).toBe("EMBEDDED_INVARIANT");
        expect(verdict.message).toContain("testkit fault armed");
        expect(verdict.later).toEqual(Array.from({ length: later }, () => "EMBEDDED_STORE_ENDED"));
        expect(verdict.closed).toBe("EMBEDDED_STORE_ENDED");
        expect(verdict.rows).toBe(1);
        expect(verdict.rowsAfterWrite).toBe(2);
      } finally {
        worker.terminate();
      }
    });
  }
});
