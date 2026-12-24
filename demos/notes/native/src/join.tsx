import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ScreenStackItem } from "react-native-screens";

import { joins, navigator, failures } from "./client";
import { said, type Failure } from "../../lib/failure";
import { decodeInvite, GONE, invitation, invitedTo, type Invite } from "../../lib/invite";
import { Scanner } from "./scanner";
import { Person } from "./mark";
import { palettes, space, text, useScheme, ios, type Palette } from "./theme";
import { Banner, Button, Empty, Loading } from "./ui";
import { useJoin, useSignal } from "../../lib/hooks";

/**
 * An invite link opened (docs/spec/sync/keys.yaml, Invited), over everything: the link's arrival
 * filed the join (`Joins`), whose token reads the app's row of the invite: who invited, who
 * is in the space, and Join, which runs the application's own `spaces.join`. An app link lands
 * here directly, with no browser page in between.
 */
export function JoinScreen({ screen, invite }: { screen: string; invite: Invite }) {
  useSignal(joins.state);
  const joining = invite.kind === "whole" ? joins.of(invite.text) : { kind: "idle" as const };
  const close = () => navigator.dismissed(screen);
  return (
    <Frame screen={screen}>
      {invite.kind === "cut" ? (
        <Empty body="Open the whole link you were sent." title="This link is missing its last part">
          <Button label="Go to Home" onPress={close} />
        </Empty>
      ) : joining.kind === "opened" ? (
        <Invited onClose={close} token={joining.token} />
      ) : joining.kind === "failed" ? (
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
 * the row, and again once someone joined by the link or it was turned off. The join spends the
 * link, so while it runs nothing reads the invite, and the space it answers opens.
 */
function Invited({ token, onClose }: { token: string; onClose: () => void }) {
  const answer = useQuery(api.invites.get, { token });
  const enter = (space: Id<"spaces">) => navigator.reset([{ kind: "space", space }]);
  const { joining, run } = useJoin(token, (error) => failures.joining(error), enter);
  if (joining.kind === "asked")
    return (
      <>
        <Loading />
        <Button kind="plain" label="Not now" onPress={onClose} />
      </>
    );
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
      failure={joining.kind === "failed" ? joining.failure : null}
      member={answer.member}
      onClose={onClose}
      onEnter={() => enter(answer.invite.space)}
      onJoin={() => void run()}
      role={answer.invite.role}
      title={answer.title}
      token={token}
    />
  );
}

function Invitation(props: {
  token: string;
  title: string | null;
  inviter: string;
  role: "editor" | "viewer";
  member: boolean;
  failure: Failure | null;
  onClose: () => void;
  onEnter: () => void;
  onJoin: () => void;
}) {
  const styles = sheets[useScheme()];
  const members = usePaginatedQuery(
    api.invites.members,
    { token: props.token },
    { initialNumItems: 8 },
  );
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
        {invitedTo(props.title)}
      </Text>
      <Text style={[text.subhead, styles.muted, styles.lede]}>
        {props.member
          ? "You’re already in this space."
          : invitation(
              props.inviter,
              props.role,
              members.results.map((one) => one.name),
              members.status === "Exhausted",
            )}
      </Text>
      {props.failure !== null ? (
        <View style={styles.failure}>
          <Banner failure={props.failure} />
        </View>
      ) : null}
      <View style={styles.actions}>
        {props.member ? (
          <Button label="Open" onPress={props.onEnter} />
        ) : (
          <>
            <Button label="Join" onPress={props.onJoin} />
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
