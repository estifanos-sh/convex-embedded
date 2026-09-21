import { describe, expect, test } from "vitest";
import { commands } from "vitest/browser";
import type {
  HostedDocumentsSyncCommandResult,
  HostedDocumentsSyncOptions,
} from "../testkit/browser/hostedSync.js";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

/** A test that replicates through the configured deployment; without one it is skipped. */
const hosted = test.skipIf(!__CONVEX_EMBEDDED_HOSTED_URL__?.trim());

describe("browser replication", () => {
  hosted(
    "converges document edits, conflicts, and snapshots across five browser devices",
    async () => {
      const response = await replicationCommands().embeddedHostedDocumentsSync({
        remoteUrl: hostedRemoteUrl(),
        timeoutMs: 60_000,
      });
      if (!response.ok) throw new Error(JSON.stringify(response.error));
      const result = response.result;

      expect(result.createIdStable).toBe(true);
      expect(result.conflictObserved).toBe(true);
      expect(result.deviceCount).toBe(5);
      expect(result.finalTitle.startsWith(`${result.runId}: offline edit from `)).toBe(true);
      expect(result.snapshotTitle).toBe(`${result.runId}: snapshot base`);
      expect(result.restoredTitle).toBe(result.snapshotTitle);
    },
    120_000,
  );
});

function hostedRemoteUrl(): string {
  const url = __CONVEX_EMBEDDED_HOSTED_URL__?.trim();
  if (!url) {
    throw new Error(
      "Set VITE_CONVEX_URL or CONVEX_URL in .env.local before running replication tests.",
    );
  }
  return url;
}

function replicationCommands(): {
  embeddedHostedDocumentsSync(
    options: HostedDocumentsSyncOptions,
  ): Promise<HostedDocumentsSyncCommandResult>;
} {
  return commands as unknown as {
    embeddedHostedDocumentsSync(
      options: HostedDocumentsSyncOptions,
    ): Promise<HostedDocumentsSyncCommandResult>;
  };
}
