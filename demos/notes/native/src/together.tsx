import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import type { PeerRoom } from "@estifanos-sh/convex-embedded/native";
import { useQuery } from "convex/react";
import { useSyncExternalStore } from "react";
import { StyleSheet, Text, View } from "react-native";

import { client, standing } from "./client";
import { Person } from "./mark";
import { corner, palettes, space, text, useScheme, type Palette } from "./theme";

import { gathered, listed } from "../../lib/together";
import { useSignal } from "./signal";

const subscribe = (listener: () => void): (() => void) => client.subscribeToPeers(listener);
const read = (): readonly PeerRoom[] | undefined => client.peers();

/**
 * A page's line while the deployment is out of reach and this device is linked directly to some of
 * the space's members (`client.peers()`, docs/spec/sync/peers.yaml, Observed): who edits together
 * now, each with their mark, and who gets it once this device is back online. A member is named by
 * the user id the space's verified keyring log names; the name is the app's own `members` row for
 * that user, and one the rows have not named yet is "Someone", never a guess.
 */
export function Together({ space: audience, me }: { space: Id<"spaces">; me: string }) {
  const styles = sheets[useScheme()];
  const offline = useSignal(standing.away);
  const rooms = useSyncExternalStore(subscribe, read);
  const room = rooms?.find((each) => each.audience === audience);
  const members = useQuery(
    api.members.named,
    room === undefined ? "skip" : { space: audience, users: room.members.map(({ user }) => user) },
  );
  if (!offline || room === undefined) return null;
  const said = gathered(
    room,
    new Map((members ?? []).map((member) => [member.user, member.name])),
    me,
  );
  if (said === undefined) return null;
  const { direct, later, together } = said;
  const after =
    later.length === 0
      ? "."
      : `; ${listed(later.map((member) => member.name))} ${later.length === 1 ? "gets" : "get"} it when you’re back online.`;
  return (
    <View accessibilityLiveRegion="polite" style={styles.line}>
      {direct.length === 0 ? null : (
        <View style={styles.marks}>
          {direct.map((member, at) => (
            <View key={member.user} style={[styles.mark, at > 0 && styles.overlap]}>
              <Person name={member.name} size={20} user={member.user} />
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
