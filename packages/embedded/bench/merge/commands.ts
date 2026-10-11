import { readFile } from "node:fs/promises";

import type { Page } from "playwright";

interface Measurement {
  bytes: number;
}

/**
 * The merge race's node-side commands: a trace from the tool's cache, which the page cannot read,
 * and the memory of the test page's agent cluster, its frames' workers included, which Chromium
 * measures only from the top-level page (`measureUserAgentSpecificMemory`), not the test's frame.
 */
export const mergeCommands = {
  mergeTraceRead: async (_commandContext: unknown, path: string): Promise<string> =>
    readFile(path, "utf8"),
  mergeMemory: async (commandContext: unknown): Promise<number | null> => {
    const { page } = commandContext as { page: Page };
    return page.evaluate(async () => {
      const measured = performance as {
        measureUserAgentSpecificMemory?(): Promise<Measurement>;
      };
      if (!crossOriginIsolated || measured.measureUserAgentSpecificMemory === undefined)
        return null;
      return (await measured.measureUserAgentSpecificMemory()).bytes;
    });
  },
};
