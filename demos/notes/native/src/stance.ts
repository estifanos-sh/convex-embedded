import { useSyncExternalStore } from "react";
import { Alert } from "react-native";

import type { Stance } from "../../lib/stance";

import { standing } from "./client";

export type { Stance };

/** Where this device's writes stand (§8.7 Offline, Syncing, Linked), said in words, never a colour. */
export function useStanding(): Stance {
  return useSyncExternalStore(standing.state.subscribe, standing.state.get);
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
      `It starts again when you reopen the app.\n\nCode: ${state.code}`,
    );
}
