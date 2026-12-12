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
export interface Stance {
  readonly kind: "synced" | "unsettled" | "dialed" | "offline" | "stopped" | "outdated";
  /** Writes this device holds that the deployment has not answered, while offline or stopped. */
  readonly unsent: number | null;
  /** The account's devices this one is linked to directly. */
  readonly links: number;
  /** What sync stopped by (`client.failure()`), its code shown on a press. */
  readonly failure: EmbeddedConnectionError | null;
}

export function standing(
  connection: ConnectionState,
  protocol: "current" | "mismatched",
  failure: EmbeddedConnectionError | null,
  session: SessionState,
): Stance {
  const links = session.kind === "open" ? session.links : 0;
  const shown = (kind: Stance["kind"], unsent: number | null = null): Stance => ({
    kind,
    unsent,
    links,
    failure,
  });
  if (protocol === "mismatched") return shown("outdated");
  if (failure !== null) return shown("stopped", connection.inflightMutations);
  if (connection.isWebSocketConnected)
    return connection.inflightMutations === 0
      ? shown("synced")
      : shown("unsettled", connection.inflightMutations);
  if (connection.hasEverConnected || connection.connectionRetries > 0)
    return shown("offline", connection.inflightMutations);
  return shown("dialed");
}

// One identity each, so `useSyncExternalStore` keeps its subscription across renders.
const protocolChanged = (notify: () => void): (() => void) => client.subscribeToProtocol(notify);
const protocolNow = (): "current" | "mismatched" => client.protocol();
const failureChanged = (notify: () => void): (() => void) => client.subscribeToFailure(notify);
const failureNow = (): EmbeddedConnectionError | null => client.failure();

function useProtocol(): "current" | "mismatched" {
  return useSyncExternalStore(protocolChanged, protocolNow);
}

function useFailure(): EmbeddedConnectionError | null {
  return useSyncExternalStore(failureChanged, failureNow);
}

export function useStanding(): Stance {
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
export function sentence(state: Stance): string | null {
  const linkedTo =
    state.links === 0
      ? null
      : `Linked to ${state.links === 1 ? "1 of your devices" : `${state.links} of your devices`}.`;
  const waiting =
    state.unsent === null || state.unsent === 0
      ? "Your edits are saved on this device."
      : `${edits(state.unsent)} ${state.unsent === 1 ? "is" : "are"} waiting to send.`;
  switch (state.kind) {
    case "outdated":
      return `Update to keep syncing. ${waiting}`;
    case "stopped":
      return `Syncing stopped. ${waiting}`;
    case "offline":
      return [`Offline. ${waiting}`, linkedTo].filter((part) => part !== null).join(" ");
    default:
      return linkedTo;
  }
}

/**
 * The standing as Home's badge says it, always: "Up to date", "Sending 2 edits", "Offline · 1 edit
 * waiting", and the devices this one is linked to, so a tester sees online, offline, what waits and
 * linked at a glance.
 */
export function badge(state: Stance): string {
  const named = {
    synced: "Up to date",
    unsettled: "Sending",
    dialed: "Connecting",
    offline: "Offline",
    stopped: "Stopped",
    outdated: "Needs an update",
  }[state.kind];
  const phase =
    state.unsent === null || state.unsent === 0
      ? named
      : state.kind === "unsettled"
        ? `Sending ${edits(state.unsent)}`
        : `${named} · ${edits(state.unsent)} waiting`;
  if (state.links === 0) return phase;
  const devices = state.links === 1 ? "1 device" : `${state.links} devices`;
  return state.kind === "synced" ? `Linked to ${devices}` : `${phase} · linked to ${devices}`;
}

/** The standing for a screen reader, always said. */
export function spoken(state: Stance): string {
  switch (state.kind) {
    case "synced":
      return "Synced";
    case "unsettled":
      return "Sending your edits";
    case "dialed":
      return "Connecting";
    default:
      return sentence(state) ?? "";
  }
}

/** That sync stopped, and the typed code it stopped by, as the web app's settings show it. */
export function explain(state: Stance): void {
  if (state.failure !== null)
    Alert.alert(
      "Syncing stopped",
      `It starts again when you reopen the app.\n\nCode: ${state.failure.code}`,
    );
}
