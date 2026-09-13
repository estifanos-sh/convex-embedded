export interface HostedDocumentsSyncOptions {
  remoteUrl: string;
  timeoutMs?: number;
}

export interface HostedDocumentsSyncResult {
  conflictObserved: boolean;
  createIdStable: boolean;
  deviceCount: number;
  finalTitle: string;
  restoredTitle: string;
  runId: string;
  snapshotTitle: string;
}

export type HostedDocumentsSyncCommandResult =
  | { ok: true; result: HostedDocumentsSyncResult }
  | {
      error: { lastState?: unknown; message: string; name: string };
      ok: false;
    };
