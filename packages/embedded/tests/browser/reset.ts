import { describe, expect, test } from "vitest";
import { commands, type BrowserCommands } from "vitest/browser";

import { getTimerTime } from "../../src/lib/time";

const SHAPES = [
  { tabs: 2, writes: [2, 3], resetters: 1 },
  { tabs: 3, writes: [1, 2, 0], resetters: 2 },
];

/** A non-leader tab resets the shared store: every tab sees it empty and keeps working. */
describe("browser reset across tabs", () => {
  for (const shape of SHAPES) {
    test(`${shape.tabs} tabs, ${shape.resetters} resetting at once`, async () => {
      const channel = `reset-${shape.tabs}-${Math.trunc(getTimerTime())}`;
      const result = await reset().embeddedResetFromFollower(channel, shape);
      expect(result.failures).toEqual([]);
      expect(result.leaders).toBe(1);
      expect(result.pendingBefore).toEqual(
        Array(shape.tabs).fill(shape.writes.reduce((sum, count) => sum + count, 0)),
      );
      expect(result.rows).toEqual(Array(shape.tabs).fill(0));
      expect(result.pendingAfter).toEqual(Array(shape.tabs).fill(0));
    }, 90_000);
  }
});

function reset(): Pick<BrowserCommands, "embeddedResetFromFollower"> {
  return commands;
}

declare module "vitest/browser" {
  interface BrowserCommands {
    embeddedResetFromFollower(
      channel: string,
      shape: { tabs: number; writes: number[]; resetters: number },
    ): Promise<{
      failures: string[];
      leaders: number;
      pendingAfter: number[];
      pendingBefore: number[];
      rows: number[];
    }>;
  }
}
