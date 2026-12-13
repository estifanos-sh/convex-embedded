import type { EmbeddedConnectionError, PausedState } from "@estifanos-sh/convex-embedded/native";
import type { SessionState } from "@estifanos-sh/convex-embedded/peer";
import type { ConnectionState } from "convex/browser";
import { useConvexConnectionState } from "convex/react";
import { useSyncExternalStore } from "react";
import { Alert } from "react-native";

import { client, linked } from "./client";

/**
 * Where this device's writes stand (§8.7 Offline, Syncing, Linked), from the connection and the
 * session: said in words, never in a colour. `links` is the account's devices this one is linked
 * to directly; `unsent` the writes this device holds that the deployment has not answered, where a
 * stance can still send or has them waiting; `failure` what sync stopped by (`client.failure()`),
 * its code shown on a press. `unsigned` is the session's wait to sign in (`client.paused()`),
 * ahead of the link's own state, as the web app orders it.
 */
export type Stance =
  | { readonly kind: "synced" | "dialed" | "outdated" | "unsigned"; readonly links: number }
  | { readonly kind: "unsettled" | "offline"; readonly unsent: number; readonly links: number }
  | {
      readonly kind: "stopped";
      readonly unsent: number;
      readonly links: number;
      readonly failure: EmbeddedConnectionError;
    };

export function standing(
  connection: ConnectionState,
  protocol: "current" | "mismatched",
  failure: EmbeddedConnectionError | null,
  paused: PausedState,
  session: SessionState,
): Stance {
  const links = session.kind === "open" ? session.links : 0;
  if (protocol === "mismatched") return { kind: "outdated", links };
  if (failure !== null)
    return { kind: "stopped", unsent: connection.inflightMutations, links, failure };
  if (paused !== null) return { kind: "unsigned", links };
  if (connection.isWebSocketConnected)
    return connection.inflightMutations === 0
      ? { kind: "synced", links }
      : { kind: "unsettled", unsent: connection.inflightMutations, links };
  if (connection.hasEverConnected || connection.connectionRetries > 0)
    return { kind: "offline", unsent: connection.inflightMutations, links };
  return { kind: "dialed", links };
}

// One identity each, so `useSyncExternalStore` keeps its subscription across renders.
const protocolChanged = (notify: () => void): (() => void) => client.subscribeToProtocol(notify);
const protocolNow = (): "current" | "mismatched" => client.protocol();
const failureChanged = (notify: () => void): (() => void) => client.subscribeToFailure(notify);
const failureNow = (): EmbeddedConnectionError | null => client.failure();
const pausedChanged = (notify: () => void): (() => void) => client.subscribeToPaused(notify);
const pausedNow = (): PausedState => client.paused();

function useProtocol(): "current" | "mismatched" {
  return useSyncExternalStore(protocolChanged, protocolNow);
}

function useFailure(): EmbeddedConnectionError | null {
  return useSyncExternalStore(failureChanged, failureNow);
}

function usePaused(): PausedState {
  return useSyncExternalStore(pausedChanged, pausedNow);
}

export function useStanding(): Stance {
  const connection = useConvexConnectionState();
  const protocol = useProtocol();
  const failure = useFailure();
  const paused = usePaused();
  const session = useSyncExternalStore(linked.state.subscribe, linked.state.get);
  return standing(connection, protocol, failure, paused, session);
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
  const waiting = (unsent: number): string =>
    unsent === 0
      ? "Your edits are saved on this device."
      : `${edits(unsent)} ${unsent === 1 ? "is" : "are"} waiting to send.`;
  switch (state.kind) {
    case "outdated":
      return "Update to keep syncing. Your edits are saved on this device.";
    case "stopped":
      return `Syncing stopped. ${waiting(state.unsent)}`;
    case "offline":
      return [`Offline. ${waiting(state.unsent)}`, linkedTo]
        .filter((part) => part !== null)
        .join(" ");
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
    unsigned: "Waiting to sign in",
    dialed: "Connecting",
    offline: "Offline",
    stopped: "Stopped",
    outdated: "Needs an update",
  }[state.kind];
  const phase =
    state.kind === "unsettled"
      ? `Sending ${edits(state.unsent)}`
      : (state.kind === "offline" || state.kind === "stopped") && state.unsent > 0
        ? `${named} · ${edits(state.unsent)} waiting`
        : named;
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
    case "unsigned":
      return "Waiting to sign in";
    default:
      return sentence(state) ?? "";
  }
}

/** That sync stopped, and the typed code it stopped by, as the web app's settings show it. */
export function explain(state: Stance): void {
  if (state.kind === "stopped")
    Alert.alert(
      "Syncing stopped",
      `It starts again when you reopen the app.\n\nCode: ${state.failure.code}`,
    );
}
