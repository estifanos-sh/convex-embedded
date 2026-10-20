import type { ConnectionState } from "convex/browser";

export type DocumentSaveState = "draft" | "error" | "saved" | "queued";

export type DocumentStatusState = DocumentSaveState | "opening";
export type DocumentStatusTone = "error" | "idle" | "progress" | "success" | "warning";

export type DocumentStatus = {
  accessibilityLabel: string;
  emphasized: boolean;
  label: string;
  tone: DocumentStatusTone;
};

export function documentStatus(
  state: DocumentStatusState,
  connection: ConnectionState,
): DocumentStatus {
  if (state === "draft") return status("Unsaved", "warning", true);
  if (state === "error") return status("Retry", "error", true);
  if (state === "opening") return status("Opening", "idle", false);
  if (state === "queued") return status("Saving", "progress", true);

  if (connection.isWebSocketConnected) {
    return connection.inflightMutations === 0
      ? status("Synced", "success", false)
      : status("Syncing", "progress", true);
  }
  if (connection.hasEverConnected || connection.connectionRetries > 0) {
    return status("Saved offline", "warning", true);
  }
  return status("Connecting", "progress", true);
}

function status(label: string, tone: DocumentStatusTone, emphasized: boolean): DocumentStatus {
  return { accessibilityLabel: label, emphasized, label, tone };
}
