import { describe, expect, test } from "vitest";
import { commands } from "vitest/browser";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

const remoteUrl = hostedRemoteUrl();

describe("browser replication", () => {
  test("converges document edits, conflicts, and snapshots across five browser devices", async () => {
    const response = await hostedCommands().embeddedHostedDocumentsSync({
      remoteUrl,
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
  }, 120_000);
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

function hostedCommands(): {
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

interface HostedDocumentsSyncOptions {
  remoteUrl: string;
  timeoutMs?: number;
}

interface HostedDocumentsSyncResult {
  conflictObserved: boolean;
  createIdStable: boolean;
  deviceCount: number;
  finalTitle: string;
  restoredTitle: string;
  runId: string;
  snapshotTitle: string;
}

type HostedDocumentsSyncCommandResult =
  | { ok: true; result: HostedDocumentsSyncResult }
  | {
      error: { lastState?: unknown; message: string; name: string };
      ok: false;
    };
