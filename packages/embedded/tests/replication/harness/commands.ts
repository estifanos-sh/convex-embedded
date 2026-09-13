import { getTimerTime } from "../../../src/lib/time.js";
import { browserDistPath } from "../../config/paths.js";
import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { HostedWaitError } from "../../testkit/browser/hostedHarness.js";
import type {
  HostedDocumentsSyncCommandResult,
  HostedDocumentsSyncOptions,
} from "../../testkit/browser/hostedSync.js";
import { runHostedDocumentsSync } from "./sync.js";

export const replicationCommands = {
  embeddedHostedDocumentsSync: async (
    commandContext: unknown,
    options: HostedDocumentsSyncOptions,
  ): Promise<HostedDocumentsSyncCommandResult> => {
    const context = commandContext as PlaywrightCommandContext;
    const browserUrl = `/@fs${browserDistPath}?hosted=${getTimerTime()}`;
    const pageUrl = new URL("/__convex_embedded_page", context.page.url()).toString();
    try {
      return {
        ok: true,
        result: await runHostedDocumentsSync(context, pageUrl, browserUrl, options),
      };
    } catch (error) {
      return {
        error: {
          message: error instanceof Error ? error.message : String(error),
          name: error instanceof Error ? error.name : "Error",
          ...(error instanceof HostedWaitError ? { lastState: error.lastState } : {}),
        },
        ok: false,
      };
    }
  },
};
