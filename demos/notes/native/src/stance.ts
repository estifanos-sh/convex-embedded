import { Alert } from "react-native";

import { edits, linkedTo, stanceWord, waiting, type Stance } from "../../lib/stance";

import { standing } from "./client";
import { useSignal } from "../../lib/hooks";

export type { Stance };

/** Where this device's writes stand (§8.7 Offline, Syncing, Linked), said in words, never a colour. */
export function useStanding(): Stance {
  return useSignal(standing.state);
}

/**
 * The standing as the one line a screen sets under its title, or `null` while there is nothing to
 * say: synced, sending, or still connecting are quiet.
 */
export function sentence(state: Stance): string | null {
  const linked = linkedTo(state.links);
  switch (state.kind) {
    case "outdated":
      return "Update to keep syncing. Your edits are saved on this device.";
    case "stopped":
      return `Syncing stopped. ${waiting(state.unsent, "device")}`;
    case "offline":
      return [`Offline. ${waiting(state.unsent, "device")}`, linked]
        .filter((part) => part !== null)
        .join(" ");
    default:
      return linked;
  }
}

/**
 * The standing as Home's badge says it, always: "Up to date", "Sending 2 edits", "Offline · 1 edit
 * waiting", and the devices this one is linked to, so a tester sees online, offline, what waits and
 * linked at a glance.
 */
export function badge(state: Stance): string {
  const named = stanceWord(state.kind, "device");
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
    case "elsewhere":
      return "Another account is active";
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
