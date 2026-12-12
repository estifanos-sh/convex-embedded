import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import type { PeerMember, PeerRoom } from "@estifanos-sh/convex-embedded/native";
import { usePaginatedQuery } from "convex/react";
import { useSyncExternalStore } from "react";
import { StyleSheet, Text, View } from "react-native";

import { client } from "./client";
import { Person } from "./mark";
import { corner, palettes, space, text, useScheme, type Palette } from "./theme";

/** "Mina", "Mina and Alex", "Mina, Alex and Sam". */
export function listed(names: readonly string[]): string {
  const last = names.at(-1) ?? "";
  return names.length < 2 ? last : `${names.slice(0, -1).join(", ")} and ${last}`;
}

const subscribe = (listener: () => void): (() => void) => client.subscribeToPeers(listener);
const read = (): readonly PeerRoom[] | undefined => client.peers();

// Whether the deployment is out of reach, as a boolean: a write's count, which moves each
// keystroke, leaves it unchanged, so it renders this line only when the link does.
const linkChanged = (listener: () => void): (() => void) =>
  client.subscribeToConnectionState(listener);
const offlineNow = (): boolean => {
  const connection = client.connectionState();
  return (
    !connection.isWebSocketConnected &&
    (connection.hasEverConnected || connection.connectionRetries > 0)
  );
};

/**
 * A page's line while the deployment is out of reach and this device is linked directly to some of
 * the space's members (`client.peers()`, docs/spec/sync/peers.yaml, Observed): who edits together
 * now, each with their mark, and who gets it once this device is back online. A member is named by
 * the user id the space's verified keyring log names; the name is the app's own `members` row for
 * that user, and one the rows have not named yet is "Someone", never a guess.
 */
export function Together({ space: audience, me }: { space: Id<"spaces">; me: string }) {
  const styles = sheets[useScheme()];
  const offline = useSyncExternalStore(linkChanged, offlineNow);
  const rooms = useSyncExternalStore(subscribe, read);
  const members = usePaginatedQuery(api.members.list, { space: audience }, { initialNumItems: 64 });
  const room = rooms?.find((each) => each.audience === audience);
  if (!offline || room === undefined) return null;
  const names = new Map(members.results.map((member) => [member.user, member.name]));
  const others = room.members.filter((member) => member.user !== me);
  const direct = others.filter((member) => member.via !== null);
  const later = others.filter((member) => member.via === null);
  const mine = room.members.some((member) => member.user === me && member.via !== null);
  if (direct.length === 0 && !mine) return null;
  const name = (member: PeerMember): string => names.get(member.user) ?? "Someone";
  const together = [...(mine ? ["your other device"] : []), ...direct.map(name)];
  const after =
    later.length === 0
      ? "."
      : `; ${listed(later.map(name))} ${later.length === 1 ? "gets" : "get"} it when you’re back online.`;
  return (
    <View accessibilityLiveRegion="polite" style={styles.line}>
      {direct.length === 0 ? null : (
        <View style={styles.marks}>
          {direct.map((member, at) => (
            <View key={member.user} style={[styles.mark, at > 0 && styles.overlap]}>
              <Person name={name(member)} size={20} user={member.user} />
            </View>
          ))}
        </View>
      )}
      <Text style={[text.footnote, styles.words]}>
        Offline. You and {listed(together)} are editing directly{after}
      </Text>
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    line: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.md,
      marginTop: space.md,
      paddingVertical: space.md,
      paddingHorizontal: space.lg,
      backgroundColor: colors.background.primary,
      borderRadius: corner.card,
      borderCurve: "continuous",
    },
    marks: { flexDirection: "row" },
    mark: { borderRadius: 11, borderWidth: 1, borderColor: colors.background.primary },
    overlap: { marginLeft: -6 },
    words: { flex: 1, color: colors.content.primary },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
