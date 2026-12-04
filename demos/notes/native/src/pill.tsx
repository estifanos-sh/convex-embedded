import type { SessionState } from "@estifanos-sh/convex-embedded/peer";
import type { ConnectionState } from "convex/browser";
import { useConvexConnectionState } from "convex/react";
import { useSyncExternalStore } from "react";
import { StyleSheet, Text, View } from "react-native";

import { client, linked } from "./client";
import { Icon, type Meaning } from "./icon";
import { icon, palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";

/** What the pill says (§8.7 Offline, Syncing, Linked), from the connection and the session. */
export interface Standing {
  readonly glyph: Meaning;
  readonly label: string;
  readonly tone: keyof Palette["status"] | "quiet";
  /** Writes this device holds that the deployment has not answered, while offline. */
  readonly unsent: number | null;
  readonly links: number;
}

export function standing(
  connection: ConnectionState,
  protocol: "current" | "mismatched",
  session: SessionState,
): Standing {
  const links = session.kind === "open" ? session.links : 0;
  const shown = (
    glyph: Meaning,
    label: string,
    tone: Standing["tone"],
    unsent: number | null = null,
  ): Standing => ({ glyph, label, tone, unsent, links });
  if (protocol === "mismatched") return shown("refused", "Update to keep syncing", "rejected");
  if (connection.isWebSocketConnected)
    return connection.inflightMutations === 0
      ? shown("synced", "Synced", "synced")
      : shown("syncing", "Syncing", "syncing");
  if (connection.hasEverConnected || connection.connectionRetries > 0)
    return shown("offline", "Offline", "offline", connection.inflightMutations);
  return shown("syncing", "Connecting", "quiet");
}

function useProtocol(): "current" | "mismatched" {
  return useSyncExternalStore(
    (notify) => client.subscribeToProtocol(notify),
    () => client.protocol(),
  );
}

export function useStanding(): Standing {
  const connection = useConvexConnectionState();
  const protocol = useProtocol();
  const session = useSyncExternalStore(linked.state.subscribe, linked.state.get);
  return standing(connection, protocol, session);
}

/**
 * Where this device's writes stand: synced, syncing, offline with what it still has to send, and
 * the devices of the account it is linked to directly. The color crossfades; the words never
 * stand in for a state that has not happened.
 */
export function StatusPill({ compact = false }: { compact?: boolean }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const state = useStanding();
  const ink = state.tone === "quiet" ? colors.content.tertiary : colors.status[state.tone];
  const fill =
    state.tone === "offline" || state.tone === "rejected" || state.tone === "peer"
      ? colors.statusBackground[state.tone]
      : colors.background.hover;
  const linkedLabel =
    state.links === 0 ? null : `Linked to ${state.links} device${state.links === 1 ? "" : "s"}`;
  const spoken = [state.label, linkedLabel].filter((part) => part !== null).join(", ");
  return (
    <View
      accessibilityLabel={spoken}
      accessibilityLiveRegion="polite"
      accessibilityRole="text"
      accessible
      style={[styles.pill, { backgroundColor: fill }]}
    >
      <Icon color={ink} medium name={state.glyph} size={icon.sm} />
      <Text maxFontSizeMultiplier={1.4} numberOfLines={1} style={[styles.label, { color: ink }]}>
        {state.label}
      </Text>
      {linkedLabel === null || compact ? null : (
        <>
          <View style={[styles.dot, { backgroundColor: colors.status.peer }]} />
          <Text maxFontSizeMultiplier={1.4} numberOfLines={1} style={styles.linked}>
            {linkedLabel}
          </Text>
        </>
      )}
    </View>
  );
}

/** What the standing says in words: its label, the devices linked, and offline what waits to send. */
export function spoken(state: Standing): string {
  return [
    state.label,
    state.links === 0 ? null : `Linked to ${state.links} device${state.links === 1 ? "" : "s"}`,
    state.unsent === null ? null : kept(state.unsent),
  ]
    .filter((part) => part !== null)
    .join(" · ");
}

function kept(count: number): string {
  return count === 0 ? "Saved on this device" : `Saved on this device · ${count} to send`;
}

/**
 * The standing as one glyph in its tone, as the home bar sets it beside the account: a peer dot
 * while the session links a device. `badge` rings it in the bar's fill to sit on the avatar.
 */
export function StatusGlyph({ badge = false }: { badge?: boolean }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const state = useStanding();
  const ink = state.tone === "quiet" ? colors.content.tertiary : colors.status[state.tone];
  return (
    <View
      accessibilityLabel={spoken(state)}
      accessibilityLiveRegion="polite"
      accessibilityRole="text"
      accessible
      style={badge ? styles.badge : styles.glyph}
    >
      <Icon color={ink} medium name={state.glyph} size={badge ? 12 : icon.sm} />
      {state.links === 0 || badge ? null : (
        <View style={[styles.dot, { backgroundColor: colors.status.peer }]} />
      )}
    </View>
  );
}

/** Under the pill while offline: the writes kept here until the deployment answers them. */
export function Unsent() {
  const styles = sheets[useScheme()];
  const state = useStanding();
  if (state.unsent === null) return null;
  return <Text style={styles.unsent}>{kept(state.unsent)}</Text>;
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    pill: {
      minHeight: 26,
      paddingHorizontal: space.sm + 2,
      flexDirection: "row",
      alignItems: "center",
      alignSelf: "flex-start",
      gap: space.xs + 2,
      borderRadius: radius.pill,
    },
    label: {
      fontFamily: type.family,
      fontSize: type.size.caption,
      fontWeight: "500",
    },
    dot: { width: 6, height: 6, borderRadius: 3 },
    glyph: { flexDirection: "row", alignItems: "center", gap: space.xs },
    badge: {
      position: "absolute",
      right: -3,
      bottom: -3,
      width: 18,
      height: 18,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 9,
      backgroundColor: colors.background.inset,
    },
    linked: {
      fontFamily: type.family,
      fontSize: type.size.caption,
      fontWeight: "500",
      color: colors.status.peer,
    },
    unsent: {
      marginTop: space.xs,
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: colors.content.tertiary,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
