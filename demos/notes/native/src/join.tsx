import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, useSyncExternalStore, type ReactNode } from "react";
import { ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ScreenStackItem } from "react-native-screens";

import { joins, navigator, failures } from "./client";
import { said, type Failure } from "../../lib/failure";
import { decodeInvite, type Invite } from "../../lib/invite";
import { Scanner } from "./scanner";
import { Person } from "./mark";
import { palettes, space, text, useScheme, ios, type Palette } from "./theme";
import { listed } from "../../lib/together";
import { Banner, Button, Empty, Loading } from "./ui";

const GONE = "Someone else joined with this link, or it was turned off. Ask for a new one.";

type JoinState = { kind: "idle" } | { kind: "asked" } | { kind: "failed"; failure: Failure };

/**
 * An invite link opened (docs/spec/sync/keys.yaml, Invited), over everything: the link's arrival
 * filed the join (`Joins`), whose token reads the app's row of the invite: who invited, who
 * is in the space, and Join, which runs the application's own `spaces.join`. An app link lands
 * here directly, with no browser page in between.
 */
export function JoinScreen({ screen, invite }: { screen: string; invite: Invite }) {
  const joining = useSyncExternalStore(joins.state.subscribe, joins.state.get);
  const close = () => navigator.dismissed(screen);
  const mine = invite.kind === "whole" && joining.kind !== "idle" && joining.text === invite.text;
  return (
    <Frame screen={screen}>
      {invite.kind === "cut" ? (
        <Empty body="Open the whole link you were sent." title="This link is missing its last part">
          <Button label="Go to Home" onPress={close} />
        </Empty>
      ) : mine && joining.kind === "opened" ? (
        <Invited onClose={close} token={joining.token} />
      ) : mine && joining.kind === "failed" ? (
        <Empty
          body={said(joining.failure)}
          failure={joining.failure}
          title="This invite didn’t open"
        >
          <Button label="Try again" onPress={() => joins.open(invite.text)} />
          <Button kind="plain" label="Not now" onPress={close} />
        </Empty>
      ) : (
        <Loading />
      )}
    </Frame>
  );
}

/** The screen an invite stands on: full height, paper, no bar (the design's Opening the link). */
function Frame({ screen, children }: { screen: string; children: ReactNode }) {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  return (
    <ScreenStackItem
      contentStyle={styles.paper}
      headerConfig={{ hidden: true }}
      onDismissed={() => navigator.dismissed(screen)}
      screenId={screen}
      stackPresentation="fullScreenModal"
    >
      <ScrollView
        contentContainerStyle={[
          styles.frame,
          { paddingTop: insets.top + space.xl, paddingBottom: insets.bottom + space.lg },
        ]}
        keyboardShouldPersistTaps="handled"
      >
        {children}
      </ScrollView>
    </ScreenStackItem>
  );
}

/**
 * The invite `token` names, as the app's row of it says: `null` until the inviter's device wrote
 * the row, and again once someone else joined by the link or it was turned off.
 */
function Invited({ token, onClose }: { token: string; onClose: () => void }) {
  const answer = useQuery(api.invites.get, { token });
  if (answer === undefined) return <Loading />;
  if (answer === null)
    return (
      <Empty body={GONE} title="This link doesn’t work anymore">
        <Button label="Go to Home" onPress={onClose} />
      </Empty>
    );
  return (
    <Invitation
      inviter={answer.invite.name}
      member={answer.member}
      onClose={onClose}
      role={answer.invite.role}
      space={answer.invite.space}
      title={answer.title}
      token={token}
    />
  );
}

function Invitation(props: {
  token: string;
  space: Id<"spaces">;
  title: string | null;
  inviter: string;
  role: "editor" | "viewer";
  member: boolean;
  onClose: () => void;
}) {
  const styles = sheets[useScheme()];
  const members = usePaginatedQuery(
    api.invites.members,
    { token: props.token },
    { initialNumItems: 8 },
  );
  const join = useMutation(api.spaces.join);
  const [joining, setJoining] = useState<JoinState>({ kind: "idle" });
  const enter = (space: Id<"spaces">) => navigator.reset([{ kind: "space", space }]);
  const run = () => {
    setJoining({ kind: "asked" });
    join({ token: props.token }).then(enter, (error: unknown) =>
      setJoining({ kind: "failed", failure: failures.joining(error) }),
    );
  };
  const named = props.title === null || props.title === "" ? "A sealed space" : props.title;
  const verb = props.role === "editor" ? "edit" : "read";
  const people = members.results.map((one) => one.name);
  const whole = members.status === "Exhausted";
  const among =
    people.length === 0
      ? ""
      : ` ${listed(whole ? people : [...people, "others"])} ${people.length === 1 && whole ? "is" : "are"} in it.`;
  return (
    <>
      <View style={styles.grow} />
      <View style={styles.faces}>
        {members.results.map((one, at) => (
          <View key={one.user} style={[styles.face, at > 0 && styles.overlap]}>
            <Person name={one.name} size={40} user={one.user} />
          </View>
        ))}
      </View>
      <Text accessibilityRole="header" style={[text.large, styles.ink]}>
        {named}
      </Text>
      <Text style={[text.subhead, styles.muted, styles.lede]}>
        {props.member
          ? "You’re already in this space."
          : `${props.inviter} invited you to ${verb}.${among}`}
      </Text>
      {joining.kind === "failed" ? (
        <View style={styles.failure}>
          <Banner failure={joining.failure} />
        </View>
      ) : null}
      <View style={styles.actions}>
        {props.member ? (
          <Button label="Open" onPress={() => enter(props.space)} />
        ) : (
          <>
            <Button busy={joining.kind === "asked"} label="Join" onPress={run} />
            <Button kind={ios ? "plain" : "secondary"} label="Not now" onPress={props.onClose} />
          </>
        )}
      </View>
      <View style={styles.grow} />
      <Text style={[text.footnote, styles.muted]}>
        Once you’ve joined, you and the others edit together directly, even with no internet when
        you’re in the same place.
      </Text>
    </>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    paper: { flex: 1, backgroundColor: colors.background.secondary },
    frame: { flexGrow: 1, paddingHorizontal: ios ? space.xl : space.xxl },
    grow: { flex: 1 },
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    faces: { flexDirection: "row", marginBottom: space.lg },
    face: {
      borderRadius: 22,
      borderWidth: 2,
      borderColor: colors.background.secondary,
    },
    overlap: { marginLeft: -10 },
    lede: { marginTop: space.sm },
    failure: { marginTop: space.lg },
    actions: { marginTop: space.xl, gap: space.sm },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };

/**
 * Scan to join: the camera reads an invite link's code, which then opens as the link itself does
 * (docs/spec/sync/keys.yaml, Invited).
 */
export function ScanJoinScreen({ screen }: { screen: string }) {
  const [wrong, setWrong] = useState(false);
  return (
    <Scanner
      hint={
        wrong
          ? "That isn’t an invite code. Scan the one a member of the space shows you."
          : "Scan the invite code a member of the space shows you."
      }
      onClose={() => navigator.dismissed(screen)}
      onScanned={(read) => {
        const invite = decodeInvite(read);
        if (invite?.kind !== "whole") {
          setWrong(true);
          return;
        }
        joins.open(invite.text);
        navigator.reset([{ kind: "join", invite }]);
      }}
      title="Scan to join"
    />
  );
}
