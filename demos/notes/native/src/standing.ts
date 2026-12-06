import type { EmbeddedConnectionError } from "@estifanos-sh/convex-embedded/native";
import type { SessionState } from "@estifanos-sh/convex-embedded/peer";
import type { ConnectionState } from "convex/browser";
import { useConvexConnectionState } from "convex/react";
import { useSyncExternalStore } from "react";
import { Alert } from "react-native";

import { client, linked } from "./client";

/**
 * Where this device's writes stand (§8.7 Offline, Syncing, Linked), from the connection and the
 * session: said in words, never in a colour.
 */
export interface Standing {
  readonly kind: "synced" | "syncing" | "connecting" | "offline" | "stopped" | "outdated";
  /** Writes this device holds that the deployment has not answered, while offline or stopped. */
  readonly unsent: number | null;
  /** The account's devices this one is linked to directly. */
  readonly links: number;
  /** What sync stopped by (`client.failure()`), its message shown on a press. */
  readonly failure: EmbeddedConnectionError | null;
}

export function standing(
  connection: ConnectionState,
  protocol: "current" | "mismatched",
  failure: EmbeddedConnectionError | null,
  session: SessionState,
): Standing {
  const links = session.kind === "open" ? session.links : 0;
  const shown = (kind: Standing["kind"], unsent: number | null = null): Standing => ({
    kind,
    unsent,
    links,
    failure,
  });
  if (protocol === "mismatched") return shown("outdated");
  if (failure !== null) return shown("stopped", connection.inflightMutations);
  if (connection.isWebSocketConnected)
    return shown(connection.inflightMutations === 0 ? "synced" : "syncing");
  if (connection.hasEverConnected || connection.connectionRetries > 0)
    return shown("offline", connection.inflightMutations);
  return shown("connecting");
}

function useProtocol(): "current" | "mismatched" {
  return useSyncExternalStore(
    (notify) => client.subscribeToProtocol(notify),
    () => client.protocol(),
  );
}

function useFailure(): EmbeddedConnectionError | null {
  return useSyncExternalStore(
    (notify) => client.subscribeToFailure(notify),
    () => client.failure(),
  );
}

export function useStanding(): Standing {
  const connection = useConvexConnectionState();
  const protocol = useProtocol();
  const failure = useFailure();
  const session = useSyncExternalStore(linked.state.subscribe, linked.state.get);
  return standing(connection, protocol, failure, session);
}

/** How many edits wait here, as a phrase: "3 edits", "1 edit". */
export function edits(count: number): string {
  return count === 1 ? "1 edit" : `${count} edits`;
}

/**
 * The standing as the one line a screen sets under its title, or `null` while there is nothing to
 * say: synced, sending, or still connecting are quiet.
 */
export function sentence(state: Standing): string | null {
  const linkedTo =
    state.links === 0
      ? null
      : `Linked directly to ${state.links === 1 ? "one of your devices" : `${state.links} of your devices`}.`;
  const waiting =
    state.unsent === null || state.unsent === 0
      ? "Everything is saved on this device."
      : `${edits(state.unsent)} waiting to send.`;
  switch (state.kind) {
    case "outdated":
      return "This version of Notes can no longer sync. Update it to carry on.";
    case "stopped":
      return `Sync stopped. ${waiting}`;
    case "offline":
      return [`No internet. ${waiting}`, linkedTo].filter((part) => part !== null).join(" ");
    default:
      return linkedTo;
  }
}

/** The standing for a screen reader, always said. */
export function spoken(state: Standing): string {
  switch (state.kind) {
    case "synced":
      return "Synced";
    case "syncing":
      return "Sending your edits";
    case "connecting":
      return "Connecting";
    default:
      return sentence(state) ?? "";
  }
}

/** Why sync stopped, in the deployment's own words. */
export function explain(state: Standing): void {
  if (state.failure !== null) Alert.alert("Why sync stopped", state.failure.message);
}
