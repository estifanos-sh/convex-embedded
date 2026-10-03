import { expect, test } from "vitest";
import { commands, server, type BrowserCommands } from "vitest/browser";

import { getTimerTime } from "../../src/lib/time";
import type { ColdStart } from "./harness/shell";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

/**
 * Offline shell law: an app built through the plugin and loaded once online loads again from a
 * cold start with no network and no server, reads what its device holds, and a write made
 * there reaches the deployment once the device reconnects.
 */
test("an app loaded once starts cold with no network, reads its device, and syncs on reconnect", async () => {
  const remoteUrl = __CONVEX_EMBEDDED_HOSTED_URL__?.trim() || null;
  const runId = `shell${getTimerTime().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

  const result = await shell().embeddedShellColdStart(server.browser, remoteUrl, runId);

  expect(result.online).toEqual([`${runId}:online`]);
  expect([...result.cold].sort()).toEqual([`${runId}:offline`, `${runId}:online`]);
  if (remoteUrl !== null) {
    expect([...result.synced].sort()).toEqual([`${runId}:offline`, `${runId}:online`]);
  }
}, 240_000);

function shell(): Pick<BrowserCommands, "embeddedShellColdStart"> {
  return commands;
}

declare module "vitest/browser" {
  interface BrowserCommands {
    embeddedShellColdStart(
      engine: string,
      remoteUrl: string | null,
      runId: string,
    ): Promise<ColdStart>;
  }
}
