import type { ConnectionState } from "convex/browser";

export type DocumentSaveState = "draft" | "error" | "saved" | "queued";

export type DocumentStatusState = DocumentSaveState | "opening";
export type DocumentStatusPhase =
  | "connecting"
  | "offline"
  | "opening"
  | "outdated"
  | "retry"
  | "saving"
  | "synced"
  | "unsaved";
export type DocumentStatusTone = "error" | "idle" | "progress" | "success" | "warning";

export type DocumentStatus = {
  accessibilityLabel: string;
  label: string;
  phase: DocumentStatusPhase;
  tone: DocumentStatusTone;
};

export function documentStatus(
  state: DocumentStatusState,
  connection: ConnectionState,
  protocol: "current" | "mismatched",
): DocumentStatus {
  if (protocol === "mismatched") return status("Update to keep syncing", "outdated", "error");
  if (state === "draft") return status("Unsaved", "unsaved", "warning");
  if (state === "error") return status("Retry", "retry", "error");
  if (state === "opening") return status("Opening", "opening", "idle");
  if (state === "queued") return status("Saving", "saving", "progress");

  if (connection.isWebSocketConnected) {
    return connection.inflightMutations === 0
      ? status("Synced", "synced", "success")
      : status("Syncing", "saving", "progress");
  }
  if (connection.hasEverConnected || connection.connectionRetries > 0) {
    return status("Saved offline", "offline", "warning");
  }
  return status("Connecting", "connecting", "progress");
}

function status(
  label: string,
  phase: DocumentStatusPhase,
  tone: DocumentStatusTone,
): DocumentStatus {
  return { accessibilityLabel: label, label, phase, tone };
}
